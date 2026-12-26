//! Turning mods, preferences and a session key into a playable setup.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::game::Version;
use crate::ini::{Ini, PASSWORD_KEY, Setting};
use crate::key::{Fingerprint, ModKind, SessionKey, SharedMod};
use crate::mods::{Mod, SEAMLESS_NEXUS_ID, Scope, Storage};
use crate::randomizer::{self, OptionsFile};

/// The me3 this launcher was checked with. It knows the changes of Elden Ring
/// 1.17, with which players reported crashes in me3 0.12 and 0.13.
const CURRENT_LOADER: Version = Version(0, 14, 0);

/// What the player chose for one mod. The list order is the load order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub id: String,
    pub enabled: bool,
    pub scope: Scope,
}

/// Adds choices for new mods and drops those of deleted ones.
pub fn update_choices(choices: &mut Vec<Choice>, mods: &[Mod]) {
    choices.retain(|choice| mods.iter().any(|m| m.id == choice.id));
    for new in mods {
        if choices.iter().any(|choice| choice.id == new.id) {
            continue;
        }
        // Two co-op versions, or two mods that replace the same game rules,
        // cannot run together, so only the first one starts out enabled.
        let clashes = choices
            .iter()
            .filter(|choice| choice.enabled)
            .any(|choice| {
                mods.iter()
                    .find(|m| m.id == choice.id)
                    .is_some_and(|other| {
                        (new.kind != ModKind::Other && new.kind == other.kind)
                            || (new.has_regulation && other.has_regulation)
                    })
            });
        let choice = Choice {
            id: new.id.clone(),
            enabled: !clashes,
            scope: new.default_scope,
        };
        // The randomizer goes last, so its files win over other mods.
        let randomizer_at = choices.iter().position(|choice| {
            mods.iter()
                .any(|m| m.id == choice.id && m.kind == ModKind::Randomizer)
        });
        choices.insert(randomizer_at.unwrap_or(choices.len()), choice);
    }
}

/// How a mod from the key relates to the player's own mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Match {
    Found(String),
    /// The mod is there, but in another version.
    OtherVersion(String),
    Missing,
}

pub fn find_match(wanted: &SharedMod, mods: &[Mod]) -> Match {
    if let Some(found) = mods.iter().find(|m| m.fingerprint == wanted.fingerprint) {
        return Match::Found(found.id.clone());
    }
    let similar = mods.iter().find(|m| {
        m.kind == wanted.kind
            && (wanted.kind != ModKind::Other
                || (wanted.nexus_id.is_some() && m.nexus_id == wanted.nexus_id)
                || m.name.eq_ignore_ascii_case(&wanted.name))
    });
    similar.map_or(Match::Missing, |m| Match::OtherVersion(m.id.clone()))
}

/// The mods to load, in order. With a key, its mods replace the player's own
/// choice of shared mods, and personal ones stay as they are.
pub fn active_mods<'a>(
    mods: &'a [Mod],
    choices: &[Choice],
    key: Option<&SessionKey>,
) -> Vec<&'a Mod> {
    let by_id = |id: &str| mods.iter().find(|m| m.id == id);
    let mine =
        |choice: &&Choice| choice.enabled && (key.is_none() || choice.scope == Scope::OnlyMe);
    let from_key = key
        .into_iter()
        .flat_map(|key| &key.mods)
        .filter_map(|wanted| match find_match(wanted, mods) {
            Match::Found(id) => by_id(&id),
            Match::OtherVersion(_) | Match::Missing => None,
        });
    let mut active: Vec<&Mod> = Vec::new();
    for candidate in from_key.chain(
        choices
            .iter()
            .filter(mine)
            .filter_map(|choice| by_id(&choice.id)),
    ) {
        if !active.iter().any(|m| m.id == candidate.id) {
            active.push(candidate);
        }
    }
    active
}

fn of_kind<'a>(active: &[&'a Mod], kind: ModKind) -> Option<&'a Mod> {
    active.iter().copied().find(|m| m.kind == kind)
}

pub fn read_seamless_ini(seamless: &Mod) -> Result<(PathBuf, Ini)> {
    let path = seamless
        .seamless_ini()
        .context("this mod has no co-op settings")?;
    let text = fs::read_to_string(&path)
        .with_context(|| format!("cannot read the co-op settings in {}", path.display()))?;
    Ok((path, Ini::new(text)))
}

/// Replaces a file in one step, so a crash cannot leave half of it.
pub fn write_atomically(path: &Path, content: &[u8]) -> Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".new");
    let temporary = path.with_file_name(name);
    fs::write(&temporary, content)
        .and_then(|()| fs::rename(&temporary, path))
        .with_context(|| format!("cannot write {}", path.display()))
}

/// Writes a session's settings to disk. Safe to repeat; files that already
/// match are left alone.
pub fn apply_key(key: &SessionKey, active: &[&Mod]) -> Result<()> {
    if let Some(seamless) = of_kind(active, ModKind::SeamlessCoop) {
        let (path, mut ini) = read_seamless_ini(seamless)?;
        let before = ini.clone();
        for setting in key.settings.iter().filter(|setting| setting.is_shared()) {
            ini.set(&setting.section, &setting.key, &setting.value)?;
        }
        if ini != before {
            write_atomically(&path, ini.as_str().as_bytes())?;
        }
    }
    if let (Some(options), Some(folder)) = (
        &key.randomizer,
        of_kind(active, ModKind::Randomizer).and_then(|m| m.package.as_ref()),
    ) {
        let path = folder.join(randomizer::SESSION_FILE);
        if fs::read_to_string(&path).ok().as_ref() != Some(options) {
            write_atomically(&path, options.as_bytes())?;
        }
    }
    Ok(())
}

/// Describes this player's setup for friends. Fills in a password if needed.
pub fn create_key(
    active: &[&Mod],
    choices: &[Choice],
    game: Option<Fingerprint>,
) -> Result<SessionKey> {
    let seamless = of_kind(active, ModKind::SeamlessCoop)
        .context("turn on Seamless Co-op first. Without it there is no session to join")?;
    let (path, mut ini) = read_seamless_ini(seamless)?;
    if ini.password().is_none() {
        let section = ini
            .settings()
            .into_iter()
            .find(Setting::is_password)
            .context("the co-op settings have no password line. Reinstall Seamless Co-op")?
            .section;
        ini.set(&section, PASSWORD_KEY, &random_password()?)?;
        write_atomically(&path, ini.as_str().as_bytes())?;
    }
    let randomizer = match of_kind(active, ModKind::Randomizer) {
        Some(found) => {
            let folder = found
                .package
                .as_deref()
                .context("randomizer has no folder")?;
            Some(randomizer::options_for_sharing(folder)?.to_yaml()?)
        }
        None => None,
    };
    let shared = |m: &&&Mod| {
        choices
            .iter()
            .any(|choice| choice.id == m.id && choice.scope == Scope::Everyone)
    };
    Ok(SessionKey {
        mods: active
            .iter()
            .filter(shared)
            .map(|m| m.to_shared())
            .collect(),
        settings: ini
            .settings()
            .into_iter()
            .filter(Setting::is_shared)
            .collect(),
        randomizer,
        game,
    })
}

pub fn random_password() -> Result<String> {
    // No characters that are easy to confuse when read out loud.
    const LETTERS: &[u8; 32] = b"abcdefghjkmnpqrstuvwxyz23456789x";
    let mut bytes = [0_u8; 12];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("no random numbers: {error}"))?;
    Ok(bytes
        .iter()
        .map(|byte| char::from(LETTERS[usize::from(byte % 32)]))
        .collect())
}

/// The parts a session consists of, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Game,
    Loader,
    Mods,
    Settings,
    Randomizer,
}

/// What the player can do about a problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fix {
    ChooseGame,
    GetLoader,
    Download(u32),
    OpenRandomizer,
    OpenGameFolder,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub text: String,
    pub fix: Option<Fix>,
    /// Playing is still possible, for example with another game version.
    pub only_warning: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub part: Part,
    pub problems: Vec<Problem>,
}

impl Check {
    pub fn is_ok(&self) -> bool {
        self.problems.is_empty()
    }
}

/// What the checks look at besides the mods.
#[derive(Debug, Clone, Copy, Default)]
pub struct Environment {
    pub game: Option<Fingerprint>,
    /// Whether these mods need me3 at all.
    pub needs_loader: bool,
    pub has_loader: bool,
    pub loader_version: Option<Version>,
    /// Another mod loader sits in the game folder.
    pub other_loader: bool,
}

pub fn check(
    environment: Environment,
    storage: &Storage,
    active: &[&Mod],
    key: Option<&SessionKey>,
) -> Vec<Check> {
    let mut checks = vec![
        Check {
            part: Part::Game,
            problems: check_game(environment, key),
        },
        Check {
            part: Part::Mods,
            problems: check_mods(storage, active, key),
        },
        Check {
            part: Part::Settings,
            problems: check_settings(active),
        },
    ];
    if environment.needs_loader {
        let mut problems = check_loader(environment);
        if matches!(active, [only] if only.kind == ModKind::SeamlessCoop) {
            problems.push(warning(
                "Put ersc_launcher.exe next to the SeamlessCoop folder. It comes with Seamless \
                 Co-op and is the recommended way to start it. Until then, me3 is used",
                None,
            ));
        }
        let loader = Check {
            part: Part::Loader,
            problems,
        };
        checks.insert(1, loader);
    }
    let randomizer = of_kind(active, ModKind::Randomizer);
    if randomizer.is_some() || key.is_some_and(|key| key.randomizer.is_some()) {
        checks.push(Check {
            part: Part::Randomizer,
            problems: check_randomizer(randomizer, key),
        });
    }
    checks
}

fn blocking(text: impl Into<String>, fix: Option<Fix>) -> Problem {
    Problem {
        text: text.into(),
        fix,
        only_warning: false,
    }
}

fn check_loader(environment: Environment) -> Vec<Problem> {
    if !environment.has_loader {
        return vec![blocking(
            "me3 is not installed. It loads the mods into the game",
            Some(Fix::GetLoader),
        )];
    }
    match environment.loader_version {
        Some(version) if version < CURRENT_LOADER => vec![warning(
            format!("me3 {version} is old. Newer Elden Ring versions can crash with it"),
            Some(Fix::GetLoader),
        )],
        _ => vec![],
    }
}

fn warning(text: impl Into<String>, fix: Option<Fix>) -> Problem {
    Problem {
        only_warning: true,
        ..blocking(text, fix)
    }
}

fn check_game(environment: Environment, key: Option<&SessionKey>) -> Vec<Problem> {
    let Some(game) = environment.game else {
        return vec![blocking(
            "Elden Ring was not found on this PC",
            Some(Fix::ChooseGame),
        )];
    };
    let mut problems = vec![];
    if key
        .and_then(|key| key.game)
        .is_some_and(|theirs| theirs != game)
    {
        problems.push(warning(
            "Your friend plays another version of Elden Ring. Update the game in Steam on both \
             PCs",
            None,
        ));
    }
    if environment.other_loader {
        problems.push(warning(
            "dinput8.dll in the game folder belongs to another mod loader and can crash the \
             game. Move it somewhere else",
            Some(Fix::OpenGameFolder),
        ));
    }
    problems
}

fn check_mods(storage: &Storage, active: &[&Mod], key: Option<&SessionKey>) -> Vec<Problem> {
    let mut problems: Vec<Problem> = key
        .into_iter()
        .flat_map(|key| &key.mods)
        .filter_map(|wanted| {
            let fix = wanted.nexus_id.map(Fix::Download);
            match find_match(wanted, &storage.mods) {
                Match::Found(_) => None,
                Match::OtherVersion(_) => Some(blocking(
                    format!("{}: your friend uses another version", wanted.name),
                    fix,
                )),
                Match::Missing => Some(blocking(
                    format!("{} is not in your mod folder", wanted.name),
                    fix,
                )),
            }
        })
        .collect();
    if of_kind(active, ModKind::SeamlessCoop).is_none()
        && let Some(folder) = storage.co_op_without_dll.first()
    {
        problems.push(blocking(
            format!(
                "Seamless Co-op is incomplete: ersc.dll is missing ({folder}). Your \
                 antivirus may have removed it. Look in Windows Security under Protection \
                 history, or download the mod again"
            ),
            Some(Fix::Download(SEAMLESS_NEXUS_ID)),
        ));
    } else if key.is_none() && active.is_empty() {
        problems.push(blocking("No mod is turned on", None));
    }
    let regulations: Vec<&str> = active
        .iter()
        .filter(|m| m.has_regulation)
        .map(|m| m.name.as_str())
        .collect();
    if let [ignored @ .., winner] = regulations.as_slice()
        && !ignored.is_empty()
    {
        problems.push(Problem {
            text: format!(
                "{} and {winner} both change the game rules. Only those of {winner} will work",
                ignored.join(", ")
            ),
            fix: None,
            only_warning: true,
        });
    }
    problems
}

fn check_settings(active: &[&Mod]) -> Vec<Problem> {
    // Without co-op there are no settings that could be wrong.
    let Some(seamless) = of_kind(active, ModKind::SeamlessCoop) else {
        return vec![];
    };
    match read_seamless_ini(seamless) {
        Err(error) => vec![blocking(format!("{error:#}"), None)],
        Ok((_, ini)) if ini.password().is_none() => vec![blocking(
            "Set a co-op password, or create a key and one is made for you",
            None,
        )],
        Ok(_) => vec![],
    }
}

fn check_randomizer(randomizer: Option<&Mod>, key: Option<&SessionKey>) -> Vec<Problem> {
    let Some(folder) = randomizer.and_then(|m| m.package.as_deref()) else {
        return vec![blocking("The randomizer is needed for this session", None)];
    };
    let last = randomizer::last_run(folder);
    let wanted = match key.and_then(|key| key.randomizer.as_deref()) {
        Some(text) => match OptionsFile::parse(text) {
            Ok(file) => Some(file.run()),
            Err(error) => return vec![blocking(format!("{error:#}"), None)],
        },
        None => None,
    };
    let problem = match (last, wanted) {
        (Some(last), Some(wanted)) if last.same_world(&wanted) => return vec![],
        (Some(_), None) => return vec![],
        (_, Some(_)) => format!(
            "Open the randomizer, choose \"Import options\" and pick {}. Then click Randomize",
            randomizer::SESSION_FILE
        ),
        (None, None) => "Open the randomizer and randomize once".to_owned(),
    };
    vec![blocking(problem, Some(Fix::OpenRandomizer))]
}

/// Whether anything stands in the way of starting the game.
pub fn can_play(checks: &[Check]) -> bool {
    checks
        .iter()
        .flat_map(|check| &check.problems)
        .all(|problem| problem.only_warning)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ini::tests::SAMPLE;
    use crate::mods::{HashCache, scan};

    const GAME: Fingerprint = Fingerprint([1; 16]);
    const READY: Environment = Environment {
        game: Some(GAME),
        needs_loader: true,
        has_loader: true,
        loader_version: Some(CURRENT_LOADER),
        other_loader: false,
    };

    /// One player's PC, as far as the launcher is concerned.
    struct Player {
        dir: tempfile::TempDir,
        storage: Storage,
        choices: Vec<Choice>,
    }

    impl Player {
        fn new(seamless: &str) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut player = Self {
                dir,
                storage: Storage::default(),
                choices: vec![],
            };
            player.write("Seamless/SeamlessCoop/ersc.dll", seamless);
            player.write("Seamless/SeamlessCoop/ersc_settings.ini", SAMPLE);
            player.write("Random/EldenRingRandomizer.exe", "exe");
            player.write("Armor/parts/a.dcx", "looks");
            player.scan();
            player
        }

        fn write(&self, relative: &str, content: &str) {
            let path = self.dir.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
        }

        fn randomize(&mut self, options: &str) {
            self.write(
                &format!("Random/spoiler_logs/{}_log_1_1.txt", options.len()),
                &format!("Options and seed: {options}\nVersion: v0.13.1\n"),
            );
            self.write("Random/regulation.bin", "random");
            self.scan();
        }

        fn scan(&mut self) {
            self.storage = scan(self.dir.path(), &mut HashCache::default()).unwrap();
            update_choices(&mut self.choices, &self.storage.mods);
        }

        fn active(&self, key: Option<&SessionKey>) -> Vec<&Mod> {
            active_mods(&self.storage.mods, &self.choices, key)
        }

        fn problems(&self, key: Option<&SessionKey>) -> Vec<Problem> {
            check(READY, &self.storage, &self.active(key), key)
                .into_iter()
                .flat_map(|check| check.problems)
                .collect()
        }

        fn ini(&self) -> String {
            fs::read_to_string(
                self.dir
                    .path()
                    .join("Seamless/SeamlessCoop/ersc_settings.ini"),
            )
            .unwrap()
        }
    }

    #[test]
    fn a_friend_with_the_key_ends_up_with_the_same_setup() {
        let mut host = Player::new("v1");
        host.randomize("enemy item bossbgm seed:42");
        host.write(
            "Seamless/SeamlessCoop/ersc_settings.ini",
            &SAMPLE.replace("= 35", "= 60"),
        );
        let key = create_key(&host.active(None), &host.choices, Some(GAME)).unwrap();
        let key = SessionKey::decode(&key.encode()).unwrap();

        let mut guest = Player::new("v1");
        guest.write(
            "Seamless/SeamlessCoop/ersc_settings.ini",
            &SAMPLE.replace("co2", "mine"),
        );
        apply_key(&key, &guest.active(Some(&key))).unwrap();

        // Only the randomizer needs the player, because it has its own window.
        let problems = guest.problems(Some(&key));
        assert_eq!(problems.len(), 1);
        assert_eq!(problems[0].fix, Some(Fix::OpenRandomizer));
        let options =
            fs::read_to_string(guest.dir.path().join("Random/session.randomizeopt")).unwrap();
        guest.randomize(&OptionsFile::parse(&options).unwrap().options);
        assert_eq!(guest.problems(Some(&key)), []);

        let password = Ini::new(host.ini()).password().unwrap();
        assert_eq!(password.len(), 12);
        assert_eq!(
            guest.ini(),
            SAMPLE
                .replace("= 35", "= 60")
                .replace("cooppassword = ", &format!("cooppassword = {password}"))
                .replace("co2", "mine")
        );
    }

    #[test]
    fn personal_mods_stay_out_of_the_key_but_keep_loading() {
        let mut host = Player::new("v1");
        host.randomize("seed:1");
        let key = create_key(&host.active(None), &host.choices, None).unwrap();
        assert!(key.mods.iter().all(|m| m.name != "Armor"));
        assert!(host.active(Some(&key)).iter().any(|m| m.name == "Armor"));
    }

    #[test]
    fn a_shared_mod_outside_the_key_is_not_loaded() {
        let mut host = Player::new("v1");
        host.randomize("seed:1");
        let key = create_key(&host.active(None), &host.choices, None).unwrap();
        let mut guest = Player::new("v1");
        guest.write("Overhaul/regulation.bin", "rules");
        guest.scan();
        assert!(
            guest
                .active(Some(&key))
                .iter()
                .all(|m| m.name != "Overhaul")
        );
    }

    #[test]
    fn another_version_is_reported_with_a_download() {
        let mut host = Player::new("v1");
        host.randomize("seed:1");
        let key = create_key(&host.active(None), &host.choices, None).unwrap();
        let mut guest = Player::new("v2");
        guest.randomize("seed:1");
        let problems = guest.problems(Some(&key));
        assert_eq!(problems.len(), 1);
        assert!(problems[0].text.contains("another version"));
        assert_eq!(problems[0].fix, Some(Fix::Download(510)));
        assert!(!problems[0].only_warning);
    }

    #[test]
    fn a_different_game_version_only_warns() {
        let mut host = Player::new("v1");
        host.randomize("seed:1");
        let other = Some(Fingerprint([9; 16]));
        let key = create_key(&host.active(None), &host.choices, other).unwrap();
        let checks = check(READY, &host.storage, &host.active(Some(&key)), Some(&key));
        assert_eq!(checks[0].problems.len(), 1);
        assert!(can_play(&checks));
    }

    #[test]
    fn playing_needs_the_game_and_the_loader() {
        let mut player = Player::new("v1");
        player.randomize("seed:1");
        let active = player.active(None);
        let environment = Environment {
            needs_loader: true,
            ..Environment::default()
        };
        let checks = check(environment, &player.storage, &active, None);
        assert!(!checks[0].is_ok());
        assert!(!checks[1].is_ok());
        assert!(!can_play(&checks));
    }

    #[test]
    fn new_mods_that_clash_start_disabled_and_the_randomizer_stays_last() {
        let mut player = Player::new("v1");
        player.randomize("seed:1");
        player.write("Overhaul/regulation.bin", "rules");
        player.write("Seamless new/ersc.dll", "v2");
        player.scan();
        let state: Vec<_> = player
            .choices
            .iter()
            .map(|choice| (choice.id.as_str(), choice.enabled))
            .collect();
        assert_eq!(
            state,
            [
                ("Armor", true),
                ("Seamless", true),
                ("Overhaul", false),
                ("Seamless new", false),
                ("Random", true),
            ]
        );
    }

    #[test]
    fn two_rule_changes_warn_about_the_loser() {
        let mut player = Player::new("v1");
        player.randomize("seed:1");
        player.write("Overhaul/regulation.bin", "rules");
        player.scan();
        for choice in &mut player.choices {
            choice.enabled = true;
        }
        let problems = player.problems(None);
        assert!(problems.iter().any(|problem| {
            problem.only_warning
                && problem
                    .text
                    .contains("Only those of Item and Enemy Randomizer will work")
        }));
    }

    #[test]
    fn an_old_or_second_loader_is_only_a_warning() {
        let environment = Environment {
            loader_version: Some(Version(0, 13, 0)),
            other_loader: true,
            ..READY
        };
        for problems in [check_loader(environment), check_game(environment, None)] {
            assert_eq!(problems.len(), 1);
            assert!(problems[0].only_warning);
        }
        assert_eq!(check_loader(READY), []);
        assert_eq!(check_game(READY, None), []);
    }

    #[test]
    fn me3_is_not_asked_for_when_it_is_not_used() {
        let environment = Environment {
            needs_loader: false,
            has_loader: false,
            ..READY
        };
        let checks = check(environment, &Storage::default(), &[], None);
        assert!(checks.iter().all(|check| check.part != Part::Loader));
    }

    #[test]
    fn co_op_alone_asks_for_its_own_launcher() {
        let player = Player::new("v1");
        let mut active = player.active(None);
        active.retain(|m| m.kind == ModKind::SeamlessCoop);
        let checks = check(READY, &player.storage, &active, None);
        let problems = &checks[1].problems;
        assert_eq!(problems.len(), 1);
        assert!(problems[0].only_warning && problems[0].text.contains("ersc_launcher.exe"));
    }

    #[test]
    fn co_op_without_its_dll_stops_the_start() {
        let storage = Storage {
            co_op_without_dll: vec!["Coop".to_owned()],
            ..Storage::default()
        };
        let problems = check_mods(&storage, &[], None);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].text.contains("ersc.dll"));
        assert!(!problems[0].only_warning);
    }
}
