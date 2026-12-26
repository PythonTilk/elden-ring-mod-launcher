//! Reading and writing the Item and Enemy Randomizer's options.
//!
//! The randomizer writes `Options and seed: …` into every spoiler log and can
//! import `.randomizeopt` files (YAML). Both formats are read here, so the
//! launcher knows which run a player has generated and can hand it on.

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub const EXE: &str = "EldenRingRandomizer.exe";
/// The file the launcher writes for the randomizer's "Import options" button.
pub const SESSION_FILE: &str = "session.randomizeopt";

/// Options that only affect one player's installation or taste. The list
/// follows `logiclessOptions` in the randomizer's source.
const PERSONAL_OPTIONS: [&str; 12] = [
    "mergemods",
    "mergegame",
    "uxm",
    "me3",
    "loose",
    "hideseed",
    "bossbgm",
    "noenvbgm",
    "crashfix",
    "utility",
    "patchseed",
    "runseed",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct OptionsFile {
    pub game: String,
    pub version: String,
    pub options: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enemy_preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper_config: Option<String>,
}

impl OptionsFile {
    pub fn parse(text: &str) -> Result<Self> {
        let file: Self =
            serde_yaml_ng::from_str(text).context("this is not a randomizer options file")?;
        if file.game != "ER" {
            bail!("these randomizer options are for another game");
        }
        Ok(file)
    }

    pub fn to_yaml(&self) -> Result<String> {
        Ok(serde_yaml_ng::to_string(self)?)
    }

    pub fn run(&self) -> Run {
        Run {
            version: self.version.clone(),
            options: self.options.clone(),
        }
    }
}

/// One randomization: the options with their seed, and the version used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub version: String,
    pub options: String,
}

impl Run {
    /// Everything that decides where items and enemies end up.
    fn logic(&self) -> BTreeSet<&str> {
        let options = self.options.split(" --preset ").next().unwrap_or_default();
        options
            .split_whitespace()
            .filter(|word| {
                let name = word.split(':').next().unwrap_or(word);
                !PERSONAL_OPTIONS.contains(&name)
            })
            .collect()
    }

    /// Whether both runs produce the same world.
    pub fn same_world(&self, other: &Self) -> bool {
        self.version == other.version && self.logic() == other.logic()
    }

    pub fn has(&self, option: &str) -> bool {
        self.options.split_whitespace().any(|word| word == option)
    }

    pub fn seed(&self) -> Option<&str> {
        self.options
            .split_whitespace()
            .find_map(|word| word.strip_prefix("seed:"))
    }

    /// Custom presets live in separate files, so the options alone are not
    /// enough to repeat such a run.
    fn uses_presets(&self) -> bool {
        self.has("customenemy") || self.has("customitem") || self.options.contains(" --preset ")
    }

    fn from_log(path: &Path) -> Option<Self> {
        let file = fs::File::open(path).ok()?;
        let mut options = None;
        for line in BufReader::new(file).lines().take(20) {
            let line = line.ok()?;
            let line = line.trim_start_matches('\u{feff}');
            if let Some(found) = line.strip_prefix("Options and seed: ") {
                options = Some(found.trim().to_owned());
            } else if let Some(version) = line.strip_prefix("Version: ") {
                return Some(Self {
                    version: version.trim().to_owned(),
                    options: options?,
                });
            }
        }
        None
    }
}

/// The run whose files are in the randomizer folder now, if there is one.
pub fn last_run(folder: &Path) -> Option<Run> {
    // A failed run leaves a log but does not write regulation.bin.
    let output = modified(&folder.join("regulation.bin"))?;
    // Names start with the date and time, so the newest log sorts last.
    let mut logs: Vec<PathBuf> = fs::read_dir(folder.join("spoiler_logs"))
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "txt")
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().contains("_log_"))
        })
        .collect();
    logs.sort();
    let newest = logs.last()?;
    if is_older_than_run(
        output,
        fs::metadata(newest).ok()?.created().ok(),
        modified(newest)?,
    ) {
        return None;
    }
    Run::from_log(newest)
}

/// Whether the output was already there when the logged run started.
fn is_older_than_run(
    output: SystemTime,
    log_created: Option<SystemTime>,
    log_finished: SystemTime,
) -> bool {
    // Copying a folder gives files a new creation time but keeps the time of
    // their last change. A log "created" after its last change was copied.
    log_created.is_some_and(|created| created <= log_finished && output < created)
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

/// The options file that repeats this player's last run.
pub fn options_for_sharing(folder: &Path) -> Result<OptionsFile> {
    let run = last_run(folder)
        .context("randomize once first, so there is a run to share with your friends")?;
    if run.uses_presets() {
        return exported_file(folder, &run).context(
            "this run uses custom presets. In the randomizer, choose \"Export options file\" \
             and save it into the randomizer's folder, then create the key again",
        );
    }
    let helper_config = if run.has("helper") {
        read_helper_config(folder)
    } else {
        None
    };
    Ok(OptionsFile {
        game: "ER".to_owned(),
        version: run.version,
        options: run.options,
        enemy_preset: None,
        item_preset: None,
        helper_config,
    })
}

fn exported_file(folder: &Path, run: &Run) -> Option<OptionsFile> {
    fs::read_dir(folder)
        .ok()?
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "randomizeopt"))
        .filter_map(|path| OptionsFile::parse(&fs::read_to_string(path).ok()?).ok())
        .find(|file| file.run().same_world(run))
}

/// The randomizer leaves comments and blank lines out when it exports this.
fn read_helper_config(folder: &Path) -> Option<String> {
    let text = fs::read_to_string(folder.join("dll").join("RandomizerHelper_config.ini")).ok()?;
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with(';'))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\r\n") + "\r\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPTIONS: &str = "bossbgm crashfix dlc enemy item scale bias:20 seed:12345";

    fn write_run(folder: &Path, options: &str) {
        fs::create_dir_all(folder.join("spoiler_logs")).unwrap();
        fs::write(
            folder
                .join("spoiler_logs")
                .join("2026-12-26_20.00.00_log_12345_00042.txt"),
            format!("Options and seed: {options}\r\nVersion: v0.13.1\r\n\r\nspoilers"),
        )
        .unwrap();
        fs::write(folder.join("regulation.bin"), "x").unwrap();
    }

    #[test]
    fn last_run_comes_from_the_newest_real_log() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(last_run(dir.path()), None);
        write_run(dir.path(), OPTIONS);
        let logs = dir.path().join("spoiler_logs");
        fs::write(logs.join("2026-12-25_20.00.00_log_1_00042.txt"), "old").unwrap();
        fs::write(logs.join("2026-12-27_20.00.00_stats_1_00042.txt"), "stats").unwrap();
        fs::write(dir.path().join("regulation.bin"), "x").unwrap();
        let run = last_run(dir.path()).unwrap();
        assert_eq!(run.version, "v0.13.1");
        assert_eq!(run.seed(), Some("12345"));
    }

    #[test]
    fn a_log_without_output_is_not_a_run() {
        let dir = tempfile::tempdir().unwrap();
        write_run(dir.path(), OPTIONS);
        fs::remove_file(dir.path().join("regulation.bin")).unwrap();
        assert_eq!(last_run(dir.path()), None);
    }

    #[test]
    fn output_of_a_failed_run_is_told_apart_from_a_copied_folder() {
        let at = |seconds| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        assert!(!is_older_than_run(at(15), Some(at(10)), at(20)));
        assert!(is_older_than_run(at(5), Some(at(10)), at(20)));
        assert!(!is_older_than_run(at(15), Some(at(99)), at(20)));
    }

    #[test]
    fn taste_does_not_change_the_world_but_the_seed_does() {
        let run = |options: &str| Run {
            version: "v0.13.1".into(),
            options: options.into(),
        };
        let mine = run(OPTIONS);
        assert!(mine.same_world(&run("dlc enemy item me3 scale bias:20 seed:12345")));
        assert!(!mine.same_world(&run("dlc enemy item scale bias:20 seed:99")));
        assert!(!mine.same_world(&run("dlc enemy item scale bias:50 seed:12345")));
        assert!(!mine.same_world(&Run {
            version: "v0.12".into(),
            ..mine.clone()
        }));
    }

    #[test]
    fn shared_options_keep_the_helper_settings() {
        let dir = tempfile::tempdir().unwrap();
        write_run(dir.path(), "enemy helper seed:5");
        fs::create_dir(dir.path().join("dll")).unwrap();
        fs::write(
            dir.path().join("dll/RandomizerHelper_config.ini"),
            "; comment\n\n[settings]\nautoEquip = true\n",
        )
        .unwrap();
        let file = options_for_sharing(dir.path()).unwrap();
        assert_eq!(
            file.helper_config.as_deref(),
            Some("[settings]\r\nautoEquip = true\r\n")
        );
        assert_eq!(OptionsFile::parse(&file.to_yaml().unwrap()).unwrap(), file);
    }

    #[test]
    fn preset_runs_need_a_matching_export() {
        let dir = tempfile::tempdir().unwrap();
        let options = "customenemy enemy seed:5 --preset My Preset";
        write_run(dir.path(), options);
        assert!(options_for_sharing(dir.path()).is_err());
        let exported = format!(
            "Game: ER\nVersion: v0.13.1\nOptions: {options}\nEnemyPreset: |\n  Classes: x\nItemPreset:\nHelperConfig: \n"
        );
        fs::write(dir.path().join("00042.randomizeopt"), exported).unwrap();
        let file = options_for_sharing(dir.path()).unwrap();
        assert_eq!(file.enemy_preset.as_deref(), Some("Classes: x\n"));
    }

    #[test]
    fn other_games_are_rejected() {
        assert!(OptionsFile::parse("Game: SDT\nVersion: v1\nOptions: x\n").is_err());
    }
}
