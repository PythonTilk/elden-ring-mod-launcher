//! Finding out why the game closed, and a text report for asking others.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::crash::{self, Crash};
use crate::game::{self, Loader};
use crate::mods::{SEAMLESS_DLL, SEAMLESS_LAUNCHER, SEAMLESS_NEXUS_ID, Storage};
use crate::randomizer;
use crate::session::Fix;

/// Lines of each log that go into the report. Chat programs cut long text.
const LOG_LINES: usize = 120;

/// What the log says about a start that failed, in words for the player.
pub fn explain(log: &str) -> Option<&'static str> {
    // The first three come from me3's own messages. The last two are crashes
    // that players reported to me3 (issues 813 and 877).
    const SIGNS: [(&str, &str); 4] = [
        (
            "Steam is required to run this game",
            "Steam is not running. Start Steam, log in and try again.",
        ),
        (
            "failed to load native mod",
            "A mod's DLL could not be loaded. Antivirus programs block some of them, and others \
             are made for another version of the game.",
        ),
        (
            "tried to defer function after init",
            "Another mod loader got in the way. Look for dinput8.dll in the game folder and move \
             it somewhere else.",
        ),
        (
            "deferred attach failed",
            "me3 could not connect to this version of Elden Ring. Update me3.",
        ),
    ];
    if let Some((_, meaning)) = SIGNS.iter().find(|(sign, _)| log.contains(sign)) {
        return Some(meaning);
    }
    let last = log.lines().rfind(|line| !line.trim().is_empty())?;
    last.contains("hooking system allocator").then_some(
        "The game stopped while me3 replaced its memory management. Compatibility mode leaves \
         that step out.",
    )
}

/// All that is known about a game that has closed.
#[derive(Debug, Default)]
pub struct Evidence<'a> {
    pub log: &'a str,
    pub played: Duration,
    /// Whether the program that started the game reported success.
    pub success: bool,
    pub crash: Option<Crash>,
    pub steam_runs: Option<bool>,
    pub used_me3: bool,
    /// When Seamless Co-op and the game were built.
    pub co_op_built: Option<u32>,
    pub game_built: Option<u32>,
}

/// What to tell the player when the game closed on its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub text: String,
    pub fix: Option<Fix>,
    /// Whether me3's compatibility mode could help.
    pub try_compatible: bool,
}

pub fn judge(evidence: &Evidence) -> Verdict {
    let seconds = evidence.played.as_secs();
    let mut text = if seconds < 2 {
        "The game did not start.".to_owned()
    } else if seconds < 120 {
        format!("The game closed after {seconds} seconds.")
    } else {
        format!("The game crashed after {} minutes.", seconds / 60)
    };
    let mut fix = None;
    let mut try_compatible = false;
    let module = evidence.crash.as_ref().map(|crash| crash.module.as_str());
    if let Some(crash) = &evidence.crash {
        text = format!(
            "{text} Windows recorded a crash in {} (code {}).",
            crash.module, crash.code
        );
    }
    let is_co_op_older = evidence.co_op_built < evidence.game_built;
    let dates = match (evidence.co_op_built, evidence.game_built) {
        (Some(co_op), Some(game)) if is_co_op_older => format!(
            " Yours was built on {}, but your game on {}.",
            crash::date(co_op),
            crash::date(game)
        ),
        _ => String::new(),
    };
    let in_co_op = module.is_some_and(|name| name.eq_ignore_ascii_case(SEAMLESS_DLL));
    if evidence.steam_runs == Some(false) {
        text += " Steam is not running. Start Steam, log in and try again.";
    } else if in_co_op || (!dates.is_empty() && explain(evidence.log).is_none()) {
        text = format!(
            "{text} Seamless Co-op probably does not fit your version of Elden Ring.{dates} \
             Download its newest version."
        );
        fix = Some(Fix::Download(SEAMLESS_NEXUS_ID));
    } else if let Some(reason) = explain(evidence.log) {
        text = format!("{text} {reason}");
        try_compatible = evidence.used_me3;
    } else if !evidence.success {
        text = format!("{text}\n{}", last_lines(evidence.log, 4));
        try_compatible = evidence.used_me3;
    } else if module.is_some() {
        text += " A mod for another version of the game can cause this. Update your mods.";
        try_compatible = evidence.used_me3;
    } else {
        text += " Neither Windows nor the logs name a reason.";
        try_compatible = evidence.used_me3;
    }
    Verdict {
        text,
        fix,
        try_compatible,
    }
}

/// Where me3 writes its log for the launcher's profile.
fn me3_log_dir() -> Option<PathBuf> {
    let dirs = directories::ProjectDirs::from("com.github", "garyttierney", "me3")?;
    Some(dirs.data_local_dir().join("logs").join("session"))
}

/// me3's newest log, if it was written after `since`.
fn newest_log(folder: &Path, since: Option<SystemTime>) -> Option<PathBuf> {
    fs::read_dir(folder)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let modified = entry.metadata().ok()?.modified().ok()?;
            let is_log = entry.path().extension().is_some_and(|ext| ext == "log");
            (is_log && since.is_none_or(|since| modified >= since))
                .then(|| (modified, entry.path()))
        })
        .max()
        .map(|(_, path)| path)
}

/// The output of whatever started the game last.
pub fn read_log(data_dir: &Path) -> String {
    read_plain(&game::log_path(data_dir)).unwrap_or_default()
}

/// me3's own log of a start at `since`.
pub fn read_me3_log(since: SystemTime) -> String {
    me3_log_dir()
        .and_then(|dir| newest_log(&dir, Some(since)))
        .and_then(|path| read_plain(&path).ok())
        .unwrap_or_default()
}

fn read_plain(path: &Path) -> std::io::Result<String> {
    fs::read(path).map(|bytes| without_colors(&String::from_utf8_lossy(&bytes)))
}

/// What the report is about.
pub struct Facts<'a> {
    pub data_dir: &'a Path,
    pub storage_dir: Option<&'a Path>,
    pub storage: &'a Storage,
    pub active: &'a [String],
    pub game_exe: Option<&'a Path>,
    pub loader: Option<&'a Loader>,
    pub compatible: bool,
    /// Whether Seamless Co-op's own launcher starts the game.
    pub own_start: bool,
}

/// A report without the co-op password and the player's Windows name.
pub fn write(facts: &Facts) -> String {
    let mut text = String::new();
    // Writing to a string cannot fail.
    let _ = fill(&mut text, facts);
    let home = directories::BaseDirs::new().map(|dirs| dirs.home_dir().to_path_buf());
    match home {
        Some(home) => without_home(&text, &home),
        None => text,
    }
}

fn fill(text: &mut String, facts: &Facts) -> std::fmt::Result {
    let version = |path: &Path| {
        fs::read(path)
            .ok()
            .and_then(|bytes| exe_version(&bytes))
            .unwrap_or_else(|| "unknown version".to_owned())
    };
    let built = |path: &Path| {
        crash::build_time(path).map_or("on an unknown date".to_owned(), |time| {
            format!("on {}", crash::date(time))
        })
    };
    writeln!(
        text,
        "Elden Ring Mod Launcher {}",
        env!("CARGO_PKG_VERSION")
    )?;
    match facts.loader {
        Some(loader) => writeln!(
            text,
            "me3: {} at {}",
            loader
                .version
                .map_or("unknown version".to_owned(), |v| v.to_string()),
            loader.path.display()
        )?,
        None => writeln!(text, "me3: not found")?,
    }
    writeln!(text, "Compatibility mode: {}", facts.compatible)?;
    let starter = if facts.own_start {
        SEAMLESS_LAUNCHER
    } else {
        "me3"
    };
    writeln!(text, "Starts with: {starter}")?;
    let steam = match game::is_steam_running() {
        Some(true) => "running",
        Some(false) => "not running",
        None => "unknown",
    };
    writeln!(text, "Steam: {steam}")?;
    match facts.game_exe {
        Some(exe) => {
            writeln!(
                text,
                "Game: {}, built {}, at {}",
                version(exe),
                built(exe),
                exe.display()
            )?;
            let folder = exe.parent().unwrap_or(exe);
            writeln!(
                text,
                "DLLs in the game folder: {}",
                dlls_in(folder).join(", ")
            )?;
        }
        None => writeln!(text, "Game: not found")?,
    }

    writeln!(text, "\n== Mods")?;
    if let Some(dir) = facts.storage_dir {
        writeln!(text, "Folder: {}", dir.display())?;
    }
    for found in &facts.storage.mods {
        let on = if facts.active.contains(&found.id) {
            "on"
        } else {
            "off"
        };
        writeln!(text, "[{on}] {} ({})", found.name, found.id)?;
        for native in &found.natives {
            writeln!(
                text,
                "    DLL {}, {}, built {}",
                native.display(),
                version(native),
                built(native)
            )?;
        }
        if let Some(package) = &found.package {
            writeln!(text, "    files {}", package.display())?;
            if let Some(run) = randomizer::last_run(package) {
                writeln!(text, "    randomized with {}: {}", run.version, run.options)?;
            }
        }
    }
    for (what, names) in [
        ("Co-op without ersc.dll", &facts.storage.co_op_without_dll),
        ("Nothing found in", &facts.storage.ignored),
        ("Packed", &facts.storage.unsupported_archives),
    ] {
        if !names.is_empty() {
            writeln!(text, "{what}: {}", names.join(", "))?;
        }
    }

    writeln!(text, "\n== Last crash on record in Windows")?;
    match crash::last_crash(game::GAME_EXE, Duration::from_hours(24)) {
        Some(crash) => writeln!(
            text,
            "{} UTC: {} {}, code {}, offset {}",
            crash.time, crash.module, crash.module_version, crash.code, crash.offset
        )?,
        None => writeln!(text, "none in the last 24 hours")?,
    }

    let mut sections = vec![("Last start", game::log_path(facts.data_dir))];
    if !facts.own_start {
        sections.insert(0, ("Profile", facts.data_dir.join("session.me3")));
        sections.extend(
            me3_log_dir()
                .and_then(|dir| newest_log(&dir, None))
                .map(|path| ("me3 log", path)),
        );
    }
    for (title, path) in sections {
        writeln!(text, "\n== {title}: {}", path.display())?;
        match read_plain(&path) {
            Ok(log) => writeln!(text, "{}", last_lines(&log, LOG_LINES))?,
            Err(error) => writeln!(text, "({error})")?,
        }
    }
    Ok(())
}

fn dlls_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
        .filter(|name| name.to_ascii_lowercase().ends_with(".dll"))
        .collect();
    names.sort_by_key(|name| name.to_ascii_lowercase());
    names
}

/// The file version Windows shows in a program's properties.
fn exe_version(bytes: &[u8]) -> Option<String> {
    // The start of a VS_FIXEDFILEINFO block: its signature and layout version.
    const START: [u8; 8] = [0xBD, 0x04, 0xEF, 0xFE, 0, 0, 1, 0];
    let at = bytes.windows(START.len()).position(|part| part == START)? + START.len();
    let part = |index: usize| {
        let pair = bytes.get(at + index..at + index + 2)?;
        Some(u16::from_le_bytes([pair[0], pair[1]]))
    };
    Some(format!(
        "{}.{}.{}.{}",
        part(2)?,
        part(0)?,
        part(6)?,
        part(4)?
    ))
}

/// Replaces the player's folder, whose name is often their real name.
fn without_home(text: &str, home: &Path) -> String {
    let home = home.to_string_lossy();
    if home.len() < 4 {
        return text.to_owned();
    }
    // Logs contain paths as they are, with doubled backslashes or with slashes.
    text.replace(&home.replace('\\', "\\\\"), "%USERPROFILE%")
        .replace(home.as_ref(), "%USERPROFILE%")
        .replace(&home.replace('\\', "/"), "%USERPROFILE%")
}

pub fn last_lines(text: &str, count: usize) -> String {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

/// Removes terminal colour codes such as `ESC [31m`.
fn without_colors(text: &str) -> String {
    let mut parts = text.split("\u{1b}[");
    let mut plain = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        let code_end = part.find(|c: char| c.is_ascii_alphabetic());
        plain.push_str(code_end.map_or("", |end| &part[end + 1..]));
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_failures_are_explained() {
        fn of(log: &str) -> &'static str {
            explain(log).unwrap_or("nothing")
        }
        assert!(of("x\nError: Steam is required to run this game\ny").contains("Start Steam"));
        assert!(of("ERROR error=tried to defer function after init").contains("dinput8.dll"));
        let crash = "INFO Resuming\nINFO hook_system_allocator: hooking system allocator\n\n";
        assert!(of(crash).contains("Compatibility mode"));
        // The same line is harmless when the start went on after it.
        assert_eq!(of(&format!("{crash}INFO loaded native")), "nothing");
        assert_eq!(of(""), "nothing");
    }

    #[test]
    fn a_closed_game_is_judged_by_all_evidence() {
        let crash = |module: &str| Crash {
            time: String::new(),
            module: module.to_owned(),
            module_version: String::new(),
            code: "c0000005".to_owned(),
            offset: String::new(),
        };
        let quiet = || Evidence {
            log: "INFO loaded native",
            played: Duration::from_secs(9),
            success: true,
            used_me3: true,
            ..Evidence::default()
        };

        let verdict = judge(&quiet());
        assert_eq!(
            verdict.text,
            "The game closed after 9 seconds. Neither Windows nor the logs name a reason."
        );
        assert!(verdict.try_compatible && verdict.fix.is_none());

        let verdict = judge(&Evidence {
            crash: Some(crash("ERSC.dll")),
            ..quiet()
        });
        assert!(verdict.text.contains("a crash in ERSC.dll (code c0000005)"));
        assert_eq!(verdict.fix, Some(Fix::Download(SEAMLESS_NEXUS_ID)));
        assert!(!verdict.try_compatible);

        let verdict = judge(&Evidence {
            co_op_built: Some(1_760_000_000),
            game_built: Some(1_790_000_000),
            ..quiet()
        });
        assert!(
            verdict
                .text
                .contains("built on 2025-10-09, but your game on 2026-09-21")
        );
        assert_eq!(verdict.fix, Some(Fix::Download(SEAMLESS_NEXUS_ID)));

        // Without co-op there is nothing to compare.
        let verdict = judge(&Evidence {
            crash: Some(crash("eldenring.exe")),
            game_built: Some(1_790_000_000),
            ..quiet()
        });
        assert!(
            verdict.text.contains("Update your mods"),
            "{}",
            verdict.text
        );

        let verdict = judge(&Evidence {
            log: "Error: Steam is required to run this game",
            played: Duration::ZERO,
            success: false,
            ..quiet()
        });
        assert!(
            verdict
                .text
                .starts_with("The game did not start. Steam is not running.")
        );

        let verdict = judge(&Evidence {
            log: "odd error",
            success: false,
            ..quiet()
        });
        assert!(verdict.text.ends_with("\nodd error"));
    }

    #[test]
    fn last_lines_skips_blank_ones() {
        assert_eq!(last_lines("a\nb\n\nc\n", 2), "b\nc");
        assert_eq!(last_lines("", 2), "");
        assert_eq!(
            without_colors("\u{1b}[31mERROR\u{1b}[0m no Steam"),
            "ERROR no Steam"
        );
    }

    #[test]
    fn file_versions_are_read() {
        let mut bytes = b"some code".to_vec();
        bytes.extend([0xBD, 0x04, 0xEF, 0xFE, 0, 0, 1, 0]);
        bytes.extend([7, 0, 2, 0, 1, 0, 3, 0]);
        assert_eq!(exe_version(&bytes).as_deref(), Some("2.7.3.1"));
        assert_eq!(exe_version(&bytes[..20]), None);
        assert_eq!(exe_version(b""), None);
    }

    #[test]
    fn the_players_folder_is_hidden() {
        let home = Path::new(r"C:\Users\Kim");
        let text = r#"C:\Users\Kim\mods "C:\\Users\\Kim\\me3" C:/Users/Kim/x"#;
        let hidden = without_home(text, home);
        assert!(!hidden.contains("Kim"), "{hidden}");
    }

    #[test]
    fn only_logs_of_this_start_count() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("old.log"), "old").unwrap();
        fs::write(dir.path().join("note.txt"), "x").unwrap();
        assert!(newest_log(dir.path(), None).unwrap().ends_with("old.log"));
        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        assert_eq!(newest_log(dir.path(), Some(later)), None);
    }

    #[test]
    fn the_report_names_versions_and_logs() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(game::log_path(dir.path()), "attached to game").unwrap();
        fs::write(dir.path().join("eldenring.exe"), "x").unwrap();
        fs::write(dir.path().join("dinput8.dll"), "x").unwrap();
        let storage = Storage {
            co_op_without_dll: vec!["Coop".to_owned()],
            ..Storage::default()
        };
        let text = write(&Facts {
            data_dir: dir.path(),
            storage_dir: None,
            storage: &storage,
            active: &[],
            game_exe: Some(&dir.path().join("eldenring.exe")),
            loader: None,
            compatible: false,
            own_start: false,
        });
        for part in [
            "me3: not found",
            "dinput8.dll",
            "without ersc.dll: Coop",
            "attached to game",
        ] {
            assert!(text.contains(part), "{part} is missing in:\n{text}");
        }
    }
}
