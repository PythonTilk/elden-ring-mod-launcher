//! The launcher's state, and the slow work it does in the background.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::crash;
use crate::game::{self, Loader, Started};
use crate::ini::Setting;
use crate::key::{Fingerprint, ModKind, SessionKey};
use crate::mods::{self, HashCache, Mod, Storage};
use crate::own_start::OwnStart;
use crate::report::{self, Evidence, Facts, Verdict};
use crate::session::{self, Check, Choice, Environment};

/// Discord refuses longer messages without a subscription.
const CHAT_LIMIT: usize = 2000;
/// A game that closes sooner than this has probably crashed while starting.
const START_TIME: Duration = Duration::from_secs(90);

/// What is remembered between starts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub storage: Option<PathBuf>,
    /// Only set when the player picked the game by hand.
    pub game_exe: Option<PathBuf>,
    pub choices: Vec<Choice>,
    /// The friend's key this launcher follows.
    pub key: Option<String>,
    /// Start without me3's changes to the game's memory management.
    pub compatible: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Good(String),
    Bad(String),
    /// The game closed soon after its start.
    Closed(Verdict),
}

/// Everything found on this PC in one scan.
#[derive(Debug, Default)]
struct Found {
    storage: Storage,
    game_exe: Option<PathBuf>,
    game: Option<Fingerprint>,
    loader: Option<Loader>,
    other_loader: bool,
}

/// A running game.
struct Running {
    /// Gets a verdict once the game is closed, if something went wrong.
    closed: Receiver<Result<Option<Verdict>>>,
}

enum Done {
    Scanned(Result<Found>),
    Unpacked(Result<()>),
    Started(Result<Running>),
    Reported(Result<String>),
}

/// A co-op setting with the explanation from the settings file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingRow {
    pub setting: Setting,
    pub help: String,
}

pub struct Launcher {
    data_dir: PathBuf,
    preferences: Preferences,
    key: Option<SessionKey>,
    found: Found,
    job: Option<(&'static str, Receiver<Done>)>,
    scan_again: bool,
    running: Option<Running>,
    report: Option<String>,
    notice: Option<Notice>,
    // Derived from the fields above by `refresh`.
    checks: Vec<Check>,
    active: Vec<String>,
    settings: Vec<SettingRow>,
    own_start: Option<OwnStart>,
}

impl Launcher {
    pub fn new(data_dir: PathBuf) -> Self {
        let mut notice = None;
        let preferences: Preferences = read_json(&preferences_path(&data_dir))
            .unwrap_or_else(|error| {
                notice = Some(Notice::Bad(format!("Your settings were reset. {error:#}")));
                None
            })
            .unwrap_or_default();
        let key = preferences
            .key
            .as_deref()
            .and_then(|text| SessionKey::decode(text).ok());
        let mut launcher = Self {
            data_dir,
            preferences,
            key,
            found: Found::default(),
            job: None,
            scan_again: false,
            running: None,
            report: None,
            notice,
            checks: vec![],
            active: vec![],
            settings: vec![],
            own_start: None,
        };
        launcher.scan();
        launcher
    }

    pub fn storage_dir(&self) -> Option<&Path> {
        self.preferences.storage.as_deref()
    }

    pub fn storage(&self) -> &Storage {
        &self.found.storage
    }

    pub fn choices(&self) -> &[Choice] {
        &self.preferences.choices
    }

    pub fn session_key(&self) -> Option<&SessionKey> {
        self.key.as_ref()
    }

    pub fn checks(&self) -> &[Check] {
        &self.checks
    }

    pub fn settings(&self) -> &[SettingRow] {
        &self.settings
    }

    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    pub fn dismiss_notice(&mut self) {
        self.notice = None;
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn game_dir(&self) -> Option<&Path> {
        self.found.game_exe.as_deref()?.parent()
    }

    pub fn is_compatible(&self) -> bool {
        self.preferences.compatible
    }

    /// Whether the installed me3 has a compatibility mode.
    pub fn can_be_compatible(&self) -> bool {
        self.found
            .loader
            .as_ref()
            .is_some_and(Loader::can_be_compatible)
    }

    pub fn set_compatible(&mut self, compatible: bool) {
        self.preferences.compatible = compatible;
        self.save_preferences();
    }

    /// Whether Seamless Co-op's own launcher starts the game instead of me3.
    pub fn uses_own_start(&self) -> bool {
        self.own_start.is_some()
    }

    /// Collects versions and logs in the background. `take_report` has them.
    pub fn collect_report(&mut self) {
        if self.job.is_some() {
            return;
        }
        let data_dir = self.data_dir.clone();
        let storage_dir = self.preferences.storage.clone();
        let storage = self.found.storage.clone();
        let active = self.active.clone();
        let game_exe = self.found.game_exe.clone();
        let loader = self.found.loader.clone();
        let compatible = self.preferences.compatible;
        let own_start = self.uses_own_start();
        self.start("Collecting the logs", move || {
            let text = report::write(&Facts {
                data_dir: &data_dir,
                storage_dir: storage_dir.as_deref(),
                storage: &storage,
                active: &active,
                game_exe: game_exe.as_deref(),
                loader: loader.as_ref(),
                compatible,
                own_start,
            });
            Done::Reported(
                session::write_atomically(&data_dir.join("report.txt"), text.as_bytes())
                    .map(|()| text),
            )
        });
    }

    /// A finished report that has not been copied yet.
    pub fn take_report(&mut self) -> Option<String> {
        self.report.take()
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir.join("save-backups")
    }

    /// What the launcher is busy with, as text for the player.
    pub fn busy(&self) -> Option<&'static str> {
        self.job.as_ref().map(|(name, _)| *name)
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.active.iter().any(|active| active == id)
    }

    pub fn find_mod(&self, id: &str) -> Option<&Mod> {
        self.found.storage.mods.iter().find(|m| m.id == id)
    }

    pub fn can_play(&self) -> bool {
        self.storage_dir().is_some()
            && self.busy().is_none()
            && !self.is_running()
            && !self.checks.is_empty()
            && session::can_play(&self.checks)
    }

    pub fn set_storage_dir(&mut self, dir: PathBuf) {
        self.preferences.storage = Some(dir);
        self.save_preferences();
        self.scan();
    }

    pub fn set_game_folder(&mut self, folder: &Path) {
        match game::game_exe_in(folder) {
            Ok(exe) => {
                self.preferences.game_exe = Some(exe);
                self.save_preferences();
                self.scan();
            }
            Err(error) => self.report(&error),
        }
    }

    /// Looks at the mod folder, the game and me3 again.
    pub fn scan(&mut self) {
        if self.job.is_some() {
            self.scan_again = true;
            return;
        }
        let storage = self.preferences.storage.clone();
        let picked = self.preferences.game_exe.clone();
        let cache_path = self.data_dir.join("hashes.json");
        self.start("Reading your mods", move || {
            Done::Scanned(scan(storage.as_deref(), picked, &cache_path))
        });
    }

    pub fn unpack_archives(&mut self) {
        let archives = self.found.storage.archives.clone();
        self.start("Unpacking", move || {
            Done::Unpacked(archives.iter().try_for_each(|archive| {
                mods::unpack(archive)?;
                Ok(())
            }))
        });
    }

    pub fn use_key(&mut self, text: &str) {
        match SessionKey::decode(text) {
            Ok(key) => {
                self.preferences.key = Some(key.encode());
                self.key = Some(key);
                self.notice = None;
                self.save_preferences();
                self.refresh();
            }
            Err(error) => self.notice = Some(Notice::Bad(sentence(&error.to_string()))),
        }
    }

    pub fn leave_session(&mut self) {
        self.key = None;
        self.preferences.key = None;
        self.save_preferences();
        self.refresh();
    }

    /// A key for this player's own setup, or the friend's key while following.
    pub fn create_key(&mut self) -> Option<String> {
        if let Some(key) = &self.key {
            return Some(key.encode());
        }
        let active = session::active_mods(&self.found.storage.mods, self.choices(), None);
        match session::create_key(&active, self.choices(), self.found.game) {
            Ok(key) => {
                let text = key.encode();
                let mut notice = "Key copied. Send it only to the people you play with, because \
                                  it contains your co-op password."
                    .to_owned();
                if text.len() > CHAT_LIMIT {
                    notice += " It is too long for one Discord message, so send it as a text file.";
                }
                self.notice = Some(Notice::Good(notice));
                self.refresh();
                Some(text)
            }
            Err(error) => {
                self.report(&error);
                None
            }
        }
    }

    pub fn change_choice(&mut self, id: &str, change: impl FnOnce(&mut Choice)) {
        if let Some(choice) = self.preferences.choices.iter_mut().find(|c| c.id == id) {
            change(choice);
            self.save_preferences();
            self.refresh();
        }
    }

    /// Swaps a mod with its neighbour in the load order.
    pub fn move_choice(&mut self, index: usize, earlier: bool) {
        let other = if earlier {
            index.checked_sub(1)
        } else {
            Some(index + 1)
        };
        let choices = &mut self.preferences.choices;
        if let Some(other) = other
            && other.max(index) < choices.len()
        {
            choices.swap(index, other);
            self.save_preferences();
            self.refresh();
        }
    }

    pub fn change_setting(&mut self, setting: &Setting) {
        let result = self.active_seamless().and_then(|seamless| {
            let (path, mut ini) = session::read_seamless_ini(seamless)?;
            ini.set(&setting.section, &setting.key, &setting.value)?;
            session::write_atomically(&path, ini.as_str().as_bytes())
        });
        if let Err(error) = result {
            self.report(&error);
        }
        self.refresh();
    }

    fn active_seamless(&self) -> Result<&Mod> {
        self.active
            .iter()
            .filter_map(|id| self.find_mod(id))
            .find(|m| m.seamless_ini().is_some())
            .context("Seamless Co-op is not turned on")
    }

    /// The randomizer that belongs to this setup, or any that is there.
    pub fn randomizer_dir(&self) -> Option<&Path> {
        let mut all = self
            .found
            .storage
            .mods
            .iter()
            .filter(|m| m.kind == crate::key::ModKind::Randomizer);
        all.clone()
            .find(|m| self.is_active(&m.id))
            .or_else(|| all.next())?
            .package
            .as_deref()
    }

    pub fn open_randomizer(&mut self) {
        if let Some(Err(error)) = self.randomizer_dir().map(game::open_randomizer) {
            self.report(&error);
        }
    }

    pub fn open(&mut self, target: impl AsRef<std::ffi::OsStr>) {
        if let Err(error) = open::that_detached(target) {
            self.report(&anyhow::Error::new(error).context("cannot open this"));
        }
    }

    pub fn play_without_mods(&mut self) {
        if let Err(error) = game::play_without_mods() {
            self.report(&error);
        }
    }

    pub fn play(&mut self) {
        self.refresh();
        if !self.can_play() {
            return;
        }
        let Some(exe) = self.found.game_exe.clone() else {
            return;
        };
        let (own_start, loader) = (self.own_start.clone(), self.found.loader.clone());
        let can_try_compatible = !self.preferences.compatible && self.can_be_compatible();
        let compatible = self.preferences.compatible && self.can_be_compatible();
        let active: Vec<Mod> = self
            .active
            .iter()
            .filter_map(|id| self.find_mod(id).cloned())
            .collect();
        let (data_dir, backups) = (self.data_dir.clone(), self.backups_dir());
        self.notice = None;
        self.start("Backing up your saves", move || {
            Done::Started((|| {
                if let Some(saves) = game::save_dir() {
                    game::back_up_saves(&saves, &backups).context(
                        "the game was not started, because your saves are not backed up",
                    )?;
                }
                let started_at = SystemTime::now();
                let started = if let Some(own) = own_start {
                    let replaced = data_dir.join("game-folder-before");
                    Started::CoOp(own.start(&exe, &data_dir, &replaced)?)
                } else {
                    let loader = loader.context("me3 is not installed")?;
                    let active: Vec<&Mod> = active.iter().collect();
                    let me3 = game::play(&loader.path, &exe, &active, &data_dir, compatible)?;
                    Started::Me3(me3)
                };
                let co_op = active.iter().find(|m| m.kind == ModKind::SeamlessCoop);
                let co_op = co_op.and_then(|m| m.natives.first().cloned());
                let (sender, closed) = channel();
                thread::spawn(move || {
                    let verdict = watch(started, started_at, &exe, co_op.as_deref(), &data_dir);
                    let verdict = verdict.map(|verdict| {
                        verdict.map(|verdict| Verdict {
                            try_compatible: verdict.try_compatible && can_try_compatible,
                            ..verdict
                        })
                    });
                    // Sending only fails when the window has been closed meanwhile.
                    let _ = sender.send(verdict);
                });
                Ok(Running { closed })
            })())
        });
    }

    /// Takes in finished background work. Returns whether to look again soon.
    pub fn poll(&mut self) -> bool {
        self.poll_game();
        let Some((_, receiver)) = &self.job else {
            return self.is_running();
        };
        let done = match receiver.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                self.notice = Some(Notice::Bad("Something went wrong. Try again.".to_owned()));
                return false;
            }
        };
        self.job = None;
        match done {
            Done::Scanned(Ok(found)) => {
                self.found = found;
                session::update_choices(&mut self.preferences.choices, &self.found.storage.mods);
                self.save_preferences();
                self.refresh();
            }
            Done::Scanned(Err(error)) => {
                self.found = Found::default();
                self.refresh();
                self.report(&error);
            }
            Done::Unpacked(result) => {
                if let Err(error) = result {
                    self.report(&error);
                }
                self.scan();
            }
            Done::Started(Ok(running)) => self.running = Some(running),
            Done::Reported(Ok(text)) => {
                self.report = Some(text);
                self.notice = Some(Notice::Good(
                    "Report copied. It has the versions, your mods and the logs, but no \
                     password. Paste it where you ask for help."
                        .to_owned(),
                ));
            }
            Done::Started(Err(error)) | Done::Reported(Err(error)) => self.report(&error),
        }
        if std::mem::take(&mut self.scan_again) {
            self.scan();
        }
        true
    }

    fn poll_game(&mut self) {
        let Some(running) = &self.running else {
            return;
        };
        let closed = match running.closed.try_recv() {
            Ok(closed) => closed,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Ok(None),
        };
        self.running = None;
        match closed {
            Ok(Some(verdict)) => self.notice = Some(Notice::Closed(verdict)),
            Ok(None) => {}
            Err(error) => self.report(&error),
        }
    }

    fn start(&mut self, name: &'static str, work: impl FnOnce() -> Done + Send + 'static) {
        let (sender, receiver) = channel();
        thread::spawn(move || {
            // Sending only fails when the window has been closed meanwhile.
            let _ = sender.send(work());
        });
        self.job = Some((name, receiver));
    }

    /// Applies the session key and works out what is still missing.
    fn refresh(&mut self) {
        let key = self.key.as_ref();
        let active = session::active_mods(&self.found.storage.mods, &self.preferences.choices, key);
        let applied = key.map_or(Ok(()), |key| session::apply_key(key, &active));
        self.own_start = OwnStart::find(&active);
        let environment = Environment {
            game: self.found.game,
            needs_loader: self.own_start.is_none(),
            has_loader: self.found.loader.is_some(),
            loader_version: self.found.loader.as_ref().and_then(|loader| loader.version),
            other_loader: self.found.other_loader,
        };
        self.checks = session::check(environment, &self.found.storage, &active, key);
        self.settings = active
            .iter()
            .filter(|m| m.seamless_ini().is_some())
            .find_map(|m| session::read_seamless_ini(m).ok())
            .map(|(_, ini)| {
                ini.settings_with_help()
                    .into_iter()
                    .map(|(setting, help)| SettingRow { setting, help })
                    .collect()
            })
            .unwrap_or_default();
        self.active = active.iter().map(|m| m.id.clone()).collect();
        if let Err(error) = applied {
            self.report(&error);
        }
    }

    fn save_preferences(&mut self) {
        if let Err(error) = write_json(&preferences_path(&self.data_dir), &self.preferences) {
            self.report(&error.context("your choices could not be saved"));
        }
    }

    fn report(&mut self, error: &anyhow::Error) {
        self.notice = Some(Notice::Bad(sentence(&format!("{error:#}"))));
    }
}

fn preferences_path(data_dir: &Path) -> PathBuf {
    data_dir.join("settings.json")
}

fn scan(storage: Option<&Path>, picked: Option<PathBuf>, cache_path: &Path) -> Result<Found> {
    // A lost cache only costs time.
    let mut cache: HashCache = read_json(cache_path).ok().flatten().unwrap_or_default();
    let game_exe = picked.filter(|exe| exe.is_file()).or_else(game::find_game);
    let storage = match storage {
        Some(storage) => {
            let mut found = mods::scan(storage, &mut cache)?;
            if let Some(game_dir) = game_exe.as_deref().and_then(Path::parent) {
                mods::add_co_op_from_game(&mut found, game_dir, &mut cache)?;
            }
            found
        }
        None => Storage::default(),
    };
    let game = match &game_exe {
        Some(exe) => Some(cache.of_files(&[("eldenring.exe".to_owned(), exe.clone())])?),
        None => None,
    };
    write_json(cache_path, &cache)?;
    Ok(Found {
        storage,
        game,
        loader: game::find_loader(),
        other_loader: game_exe.as_deref().is_some_and(game::has_other_loader),
        game_exe,
    })
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    session::write_atomically(path, &serde_json::to_vec_pretty(value)?)
}

/// Errors are written lowercase so they can be chained; players see sentences.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let start = chars.next().map(|c| c.to_uppercase().to_string());
    let mut text = start.unwrap_or_default() + chars.as_str();
    if !text.ends_with(['.', '!', '?']) {
        text.push('.');
    }
    text
}

/// Waits for the end of the game and finds out whether something went wrong.
fn watch(
    started: Started,
    started_at: SystemTime,
    game_exe: &Path,
    co_op_dll: Option<&Path>,
    data_dir: &Path,
) -> Result<Option<Verdict>> {
    let used_me3 = matches!(started, Started::Me3(_));
    let ended = started.wait()?;
    let was_short = !ended.success || ended.played < START_TIME;
    // Windows needs a moment to record a crash.
    let attempts = if was_short && cfg!(windows) { 4 } else { 1 };
    let crash = (0..attempts).find_map(|attempt| {
        thread::sleep(Duration::from_secs(attempt));
        let since = started_at.elapsed().unwrap_or(ended.played);
        crash::last_crash(game::GAME_EXE, since)
    });
    if !was_short && crash.is_none() {
        return Ok(None);
    }
    let mut log = report::read_log(data_dir);
    if used_me3 {
        log = format!("{log}\n{}", report::read_me3_log(started_at));
    }
    let co_op_built = co_op_dll.and_then(crash::build_time);
    let verdict = report::judge(&Evidence {
        log: &log,
        played: ended.played,
        success: ended.success,
        crash,
        steam_runs: game::is_steam_running(),
        used_me3,
        co_op_built,
        // Only worth a comparison if both dates are known.
        game_built: co_op_built.and_then(|_| crash::build_time(game_exe)),
    });
    // The report shows this log, so it should tell the end as well.
    let log = File::options().append(true).open(game::log_path(data_dir));
    if let Ok(mut log) = log {
        let _ = writeln!(log, "\n{}", verdict.text);
    }
    Ok(Some(verdict))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_become_sentences() {
        assert_eq!(sentence("cannot open x: denied"), "Cannot open x: denied.");
        assert_eq!(sentence("Done."), "Done.");
        assert_eq!(sentence(""), ".");
    }
}
