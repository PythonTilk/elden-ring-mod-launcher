//! Finding and starting the game, and keeping saves safe.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use zip::write::SimpleFileOptions;

use crate::key::ModKind;
use crate::mods::Mod;
use crate::randomizer;

const STEAM_APP_ID: u32 = 1_245_620;
pub const GAME_EXE: &str = "eldenring.exe";
/// Save used for modded solo play. The normal save stays untouched, because
/// taking modded items online can lead to a ban.
const SOLO_SAVE: &str = "ER0000-modded.sl2";
const BACKUPS_KEPT: usize = 10;

/// Looks the game up in the Steam libraries.
pub fn find_game() -> Option<PathBuf> {
    let steam = steamlocate::locate().ok()?;
    let (app, library) = steam.find_app(STEAM_APP_ID).ok()??;
    let exe = library.resolve_app_dir(&app).join("Game").join(GAME_EXE);
    exe.is_file().then_some(exe)
}

/// Steam notes its process here and writes 0 when it closes.
#[cfg(windows)]
pub fn is_steam_running() -> Option<bool> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let id: u32 = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam\ActiveProcess")
        .ok()?
        .get_value("pid")
        .ok()?;
    Some(id != 0)
}

#[cfg(not(windows))]
pub fn is_steam_running() -> Option<bool> {
    None
}

/// A me3 version such as 0.14.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// Reads the output of `me3 --version`.
    fn parse(text: &str) -> Option<Self> {
        let number = text.split_whitespace().nth(1)?;
        let number = number.split(['-', '+']).next()?;
        let mut parts = number.split('.').map(|part| part.parse().ok());
        Some(Self(parts.next()??, parts.next()??, parts.next()??))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The installed me3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loader {
    pub path: PathBuf,
    pub version: Option<Version>,
}

impl Loader {
    /// Whether this me3 can leave the game's memory management alone.
    pub fn can_be_compatible(&self) -> bool {
        self.version >= Some(Version(0, 10, 0))
    }
}

pub fn find_loader() -> Option<Loader> {
    let path = find_me3()?;
    let mut command = Command::new(&path);
    command.arg("--version").stdin(Stdio::null());
    without_console(&mut command);
    let version = command
        .output()
        .ok()
        .and_then(|output| Version::parse(&String::from_utf8_lossy(&output.stdout)));
    Some(Loader { path, version })
}

/// Elden Mod Loader and others hook in with this file, also when me3 runs.
pub fn has_other_loader(game_exe: &Path) -> bool {
    game_exe.with_file_name("dinput8.dll").is_file()
}

/// Looks for me3 where its installer puts it, then on the `PATH`.
fn find_me3() -> Option<PathBuf> {
    let name = if cfg!(windows) { "me3.exe" } else { "me3" };
    me3_install_dir()
        .map(|dir| dir.join("bin").join(name))
        .into_iter()
        .chain(
            std::env::var_os("PATH")
                .iter()
                .flat_map(std::env::split_paths)
                .map(|dir| dir.join(name)),
        )
        .find(|path| path.is_file())
}

#[cfg(windows)]
fn me3_install_dir() -> Option<PathBuf> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\garyttierney\me3")
        .ok()?
        .get_value::<String, _>("Install_Dir")
        .ok()
        .map(PathBuf::from)
}

#[cfg(not(windows))]
fn me3_install_dir() -> Option<PathBuf> {
    None
}

#[derive(Serialize)]
struct Profile<'a> {
    #[serde(rename = "profileVersion")]
    version: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    savefile: Option<&'a str>,
    supports: [Supports<'a>; 1],
    packages: Vec<Source<'a>>,
    natives: Vec<Source<'a>>,
}

#[derive(Serialize)]
struct Supports<'a> {
    game: &'a str,
}

#[derive(Serialize)]
struct Source<'a> {
    path: &'a Path,
}

/// The me3 profile for these mods. me3 lets later packages win.
pub fn render_profile(active: &[&Mod]) -> Result<String> {
    let has_coop = active.iter().any(|m| m.kind == ModKind::SeamlessCoop);
    let coop_first = active
        .iter()
        .filter(|m| m.kind == ModKind::SeamlessCoop)
        .chain(active.iter().filter(|m| m.kind != ModKind::SeamlessCoop));
    let profile = Profile {
        version: "v1",
        // Seamless Co-op already keeps its own save.
        savefile: (!has_coop).then_some(SOLO_SAVE),
        supports: [Supports { game: "eldenring" }],
        packages: active
            .iter()
            .filter_map(|m| m.package.as_deref())
            .map(|path| Source { path })
            .collect(),
        natives: coop_first
            .flat_map(|m| &m.natives)
            .map(|path| Source { path })
            .collect(),
    };
    Ok(toml::to_string(&profile)?)
}

/// Starts the game with the given mods and returns the running me3 process.
/// Its output goes to `last-start.log` in the data folder.
///
/// `compatible` leaves the game's memory management as it is. me3 replaces it
/// to give mods more memory, which crashes some versions of the game.
pub fn play(
    me3: &Path,
    game_exe: &Path,
    active: &[&Mod],
    data_dir: &Path,
    compatible: bool,
) -> Result<Child> {
    let profile = data_dir.join("session.me3");
    fs::write(&profile, render_profile(active)?).context("cannot write the me3 profile")?;
    let log = File::create(log_path(data_dir))?;
    let mut command = Command::new(me3);
    command
        .arg("launch")
        .arg("--exe")
        .arg(game_exe)
        .arg("--profile")
        .arg(&profile)
        .args(compatible.then_some("--no-mem-patch"))
        .current_dir(data_dir)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    without_console(&mut command);
    command.spawn().context("cannot start me3")
}

/// A started game.
#[derive(Debug)]
pub enum Started {
    /// me3 runs as long as the game does.
    Me3(Child),
    /// Seamless Co-op's launcher starts the game and leaves.
    CoOp(Child),
}

/// How a game ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    pub success: bool,
    pub played: Duration,
}

impl Started {
    /// Blocks until the game is closed.
    pub fn wait(self) -> Result<Ended> {
        match self {
            Self::Me3(mut me3) => {
                let start = Instant::now();
                Ok(Ended {
                    success: me3.wait()?.success(),
                    played: start.elapsed(),
                })
            }
            Self::CoOp(mut launcher) => {
                let start = Instant::now();
                let mut left_at = None;
                let has_given_up = move || {
                    if left_at.is_none() && !matches!(launcher.try_wait(), Ok(None)) {
                        left_at = Some(Instant::now());
                    }
                    start.elapsed() > Duration::from_mins(2)
                        || left_at.is_some_and(|at| at.elapsed() > Duration::from_secs(15))
                };
                let played = watch(|| is_running(GAME_EXE), has_given_up, std::thread::sleep)?;
                Ok(Ended {
                    success: true,
                    played: played.unwrap_or_default(),
                })
            }
        }
    }
}

/// Waits for the game to appear and to close again. Returns how long it ran.
fn watch(
    mut is_running: impl FnMut() -> Result<bool>,
    mut has_given_up: impl FnMut() -> bool,
    pause: impl Fn(Duration),
) -> Result<Option<Duration>> {
    while !is_running()? {
        if has_given_up() {
            return Ok(None);
        }
        pause(Duration::from_millis(500));
    }
    let start = Instant::now();
    while is_running()? {
        let is_starting = start.elapsed() < Duration::from_mins(2);
        pause(Duration::from_secs(if is_starting { 1 } else { 10 }));
    }
    Ok(Some(start.elapsed()))
}

/// Whether a program with this file name runs.
#[cfg(windows)]
fn is_running(name: &str) -> Result<bool> {
    let mut command = Command::new("tasklist");
    command
        .args(["/FO", "CSV", "/NH", "/FI"])
        .arg(format!("IMAGENAME eq {name}"))
        .stdin(Stdio::null());
    without_console(&mut command);
    let output = command.output().context("cannot list running programs")?;
    let list = String::from_utf8_lossy(&output.stdout).to_ascii_lowercase();
    Ok(list.contains(&format!("\"{}\"", name.to_ascii_lowercase())))
}

#[cfg(not(windows))]
fn is_running(name: &str) -> Result<bool> {
    let output = Command::new("pgrep").arg("-x").arg(name).output()?;
    Ok(output.status.success())
}

pub fn log_path(data_dir: &Path) -> PathBuf {
    data_dir.join("last-start.log")
}

/// Hides the console window. Also makes sure that Windows records crashes, even
/// if the launcher itself was started by a program that turned this off.
#[cfg(windows)]
pub fn without_console(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_DEFAULT_ERROR_MODE: u32 = 0x0400_0000;
    command.creation_flags(CREATE_NO_WINDOW | CREATE_DEFAULT_ERROR_MODE);
}

#[cfg(not(windows))]
pub fn without_console(_command: &mut Command) {}

/// Starts the untouched game through Steam, with Easy Anti-Cheat.
pub fn play_without_mods() -> Result<()> {
    open::that(format!("steam://rungameid/{STEAM_APP_ID}")).context("cannot reach Steam")
}

/// Opens the randomizer's own window. It expects to run in its folder.
pub fn open_randomizer(folder: &Path) -> Result<()> {
    Command::new(folder.join(randomizer::EXE))
        .current_dir(folder)
        .spawn()
        .context("cannot start the randomizer")?;
    Ok(())
}

/// Where Elden Ring keeps its saves on Windows.
pub fn save_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join("EldenRing");
    dir.is_dir().then_some(dir)
}

/// Packs all saves into a dated ZIP and deletes the oldest backups.
/// Returns `None` when there is nothing to back up.
pub fn back_up_saves(saves: &Path, backups: &Path) -> Result<Option<PathBuf>> {
    let files: Vec<_> = walkdir::WalkDir::new(saves)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_file())
        .map(walkdir::DirEntry::into_path)
        .filter(|path| {
            path.file_stem()
                .is_some_and(|name| name.to_string_lossy().starts_with("ER0000"))
                && path.extension().is_none_or(|ext| ext != "bak")
        })
        .collect();
    if files.is_empty() {
        return Ok(None);
    }
    fs::create_dir_all(backups)?;
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let target = backups.join(format!("saves-{seconds}.zip"));
    let partial = target.with_extension("partial");
    let mut zip = zip::ZipWriter::new(File::create(&partial)?);
    let options = SimpleFileOptions::default().compression_level(Some(1));
    for path in files {
        let name = path
            .strip_prefix(saves)?
            .to_string_lossy()
            .replace('\\', "/");
        zip.start_file(name, options)?;
        io::copy(&mut File::open(&path)?, &mut zip)
            .with_context(|| format!("cannot back up {}", path.display()))?;
    }
    zip.finish()?.flush()?;
    fs::rename(&partial, &target)?;
    delete_old_backups(backups)?;
    Ok(Some(target))
}

fn delete_old_backups(backups: &Path) -> Result<()> {
    let mut old: Vec<PathBuf> = fs::read_dir(backups)?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.strip_prefix("saves-")?.strip_suffix(".zip"))
                .is_some_and(|time| time.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    old.sort();
    let surplus = old.len().saturating_sub(BACKUPS_KEPT);
    for path in &old[..surplus] {
        fs::remove_file(path)?;
    }
    Ok(())
}

/// The game executable inside whatever folder the player picked.
pub fn game_exe_in(folder: &Path) -> Result<PathBuf> {
    [folder.join(GAME_EXE), folder.join("Game").join(GAME_EXE)]
        .into_iter()
        .find(|path| path.is_file())
        .map_or_else(
            || bail!("there is no {GAME_EXE} in {}", folder.display()),
            Ok,
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Fingerprint;
    use crate::mods::Scope;

    #[test]
    fn me3_versions_are_read_and_compared() {
        let version = Version::parse("me3 0.14.0\n").unwrap();
        assert_eq!(version, Version(0, 14, 0));
        assert_eq!(version.to_string(), "0.14.0");
        assert!(version > Version(0, 9, 12));
        assert_eq!(Version::parse("me3 1.2.3-rc.1"), Some(Version(1, 2, 3)));
        assert_eq!(Version::parse("me3"), None);
        assert_eq!(Version::parse("me3 one.two.three"), None);
    }

    #[test]
    fn a_game_is_watched_from_start_to_end() {
        let run = |states: &[bool], patience: usize| {
            let mut states = states.iter();
            let mut asked = 0;
            let is_running = || Ok(*states.next().unwrap_or(&false));
            let has_given_up = || {
                asked += 1;
                asked > patience
            };
            watch(is_running, has_given_up, |_| {}).unwrap().is_some()
        };
        assert!(run(&[false, false, true, true, false], 5));
        assert!(!run(&[false, false, true], 1));
    }

    #[test]
    fn running_programs_are_found() {
        // This test itself runs. Linux cuts names after 15 characters.
        let own = std::env::current_exe().unwrap();
        let own = own.file_name().unwrap().to_str().unwrap();
        let own = if cfg!(windows) { own } else { &own[..15] };
        assert!(is_running(own).unwrap());
        assert!(!is_running("no-such-game.exe").unwrap());
    }

    fn sample(kind: ModKind, package: Option<&str>, native: Option<&str>) -> Mod {
        Mod {
            id: "x".into(),
            name: "x".into(),
            kind,
            nexus_id: None,
            package: package.map(PathBuf::from),
            natives: native.map(PathBuf::from).into_iter().collect(),
            has_regulation: false,
            default_scope: Scope::Everyone,
            fingerprint: Fingerprint([0; 16]),
        }
    }

    #[test]
    fn profile_loads_coop_first_and_keeps_package_order() {
        let other = sample(ModKind::Other, Some(r"C:\mods\a b"), Some(r"C:\mods\a.dll"));
        let coop = sample(ModKind::SeamlessCoop, None, Some(r"C:\mods\ersc.dll"));
        let random = sample(ModKind::Randomizer, Some(r"C:\mods\random"), None);
        let text = render_profile(&[&other, &random, &coop]).unwrap();
        let value: toml::Table = text.parse().unwrap();
        assert_eq!(value["profileVersion"].as_str(), Some("v1"));
        assert_eq!(value["supports"][0]["game"].as_str(), Some("eldenring"));
        assert_eq!(value["packages"][0]["path"].as_str(), Some(r"C:\mods\a b"));
        assert_eq!(
            value["packages"][1]["path"].as_str(),
            Some(r"C:\mods\random")
        );
        assert_eq!(
            value["natives"][0]["path"].as_str(),
            Some(r"C:\mods\ersc.dll")
        );
        assert!(!value.contains_key("savefile"));
    }

    #[test]
    fn solo_play_uses_its_own_save() {
        let other = sample(ModKind::Other, Some("a"), None);
        let text = render_profile(&[&other]).unwrap();
        assert!(text.contains(SOLO_SAVE));
    }

    #[test]
    fn backups_hold_the_saves_and_old_ones_go() {
        let dir = tempfile::tempdir().unwrap();
        let saves = dir.path().join("EldenRing");
        let backups = dir.path().join("backups");
        assert_eq!(back_up_saves(&saves, &backups).unwrap(), None);

        fs::create_dir_all(saves.join("7656")).unwrap();
        for name in ["ER0000.sl2", "ER0000.co2", "ER0000.sl2.bak"] {
            fs::write(saves.join("7656").join(name), name).unwrap();
        }
        fs::create_dir_all(&backups).unwrap();
        for time in 1_000_000_000..1_000_000_012 {
            fs::write(backups.join(format!("saves-{time}.zip")), "old").unwrap();
        }
        fs::write(backups.join("saves-mine.zip"), "keep").unwrap();

        let made = back_up_saves(&saves, &backups).unwrap().unwrap();
        let mut zip = zip::ZipArchive::new(File::open(&made).unwrap()).unwrap();
        assert_eq!(zip.len(), 2);
        let mut content = String::new();
        io::Read::read_to_string(&mut zip.by_name("7656/ER0000.co2").unwrap(), &mut content)
            .unwrap();
        assert_eq!(content, "ER0000.co2");
        assert!(backups.join("saves-mine.zip").exists());
        assert_eq!(fs::read_dir(&backups).unwrap().count(), BACKUPS_KEPT + 1);
    }

    #[test]
    fn the_game_is_found_in_either_folder() {
        let dir = tempfile::tempdir().unwrap();
        assert!(game_exe_in(dir.path()).is_err());
        fs::create_dir(dir.path().join("Game")).unwrap();
        let exe = dir.path().join("Game").join(GAME_EXE);
        fs::write(&exe, "x").unwrap();
        assert_eq!(game_exe_in(dir.path()).unwrap(), exe);
        assert_eq!(game_exe_in(&dir.path().join("Game")).unwrap(), exe);
    }
}
