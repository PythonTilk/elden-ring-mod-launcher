//! Finding out why the game closed, and a text report for asking others.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::game::{self, Loader};
use crate::mods::Storage;
use crate::randomizer;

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

/// Everything that was logged about the last start, oldest first.
pub fn read_logs(data_dir: &Path, since: Option<SystemTime>) -> String {
    let own = Some(game::log_path(data_dir));
    let me3 = me3_log_dir().and_then(|dir| newest_log(&dir, since));
    [own, me3]
        .into_iter()
        .flatten()
        .filter_map(|path| fs::read(path).ok())
        .map(|bytes| without_colors(&String::from_utf8_lossy(&bytes)))
        .collect::<Vec<_>>()
        .join("\n")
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
    match facts.game_exe {
        Some(exe) => {
            writeln!(text, "Game: {} at {}", version(exe), exe.display())?;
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
            writeln!(text, "    DLL {}, {}", native.display(), version(native))?;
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

    let read = |path: PathBuf| {
        fs::read(path).map(|bytes| without_colors(&String::from_utf8_lossy(&bytes)))
    };
    let mut sections = vec![
        ("Profile", facts.data_dir.join("session.me3")),
        ("Last start", game::log_path(facts.data_dir)),
    ];
    sections.extend(
        me3_log_dir()
            .and_then(|dir| newest_log(&dir, None))
            .map(|path| ("me3 log", path)),
    );
    for (title, path) in sections {
        writeln!(text, "\n== {title}: {}", path.display())?;
        match read(path) {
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
