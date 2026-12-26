//! Starting the game with Seamless Co-op's own launcher, as its author
//! instructs. It loads nothing but Seamless Co-op, so other mods need me3.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use anyhow::{Context, Result, bail};
use walkdir::WalkDir;

use crate::game;
use crate::key::ModKind;
use crate::mods::{Mod, SEAMLESS_LAUNCHER};

const FOLDER: &str = "SeamlessCoop";
/// Windows refuses to start a program that asks for administrator rights.
const ELEVATION_REQUIRED: i32 = 740;

/// Seamless Co-op as it was downloaded: a folder with a launcher beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnStart {
    folder: PathBuf,
    launcher: PathBuf,
}

impl OwnStart {
    /// Returns `None` if these mods need me3.
    pub fn find(active: &[&Mod]) -> Option<Self> {
        let [only] = active else {
            return None;
        };
        if only.kind != ModKind::SeamlessCoop {
            return None;
        }
        let folder = only.natives.first()?.parent()?;
        if !folder.file_name()?.eq_ignore_ascii_case(FOLDER) {
            return None;
        }
        let launcher = folder.with_file_name(SEAMLESS_LAUNCHER);
        launcher.is_file().then(|| Self {
            folder: folder.to_path_buf(),
            launcher,
        })
    }

    /// Copies the mod next to the game, where its launcher looks for it, and
    /// starts it. `replaced` keeps what was there before the first copy.
    pub fn start(&self, game_exe: &Path, data_dir: &Path, replaced: &Path) -> Result<Child> {
        let game_dir = game_exe.parent().context("the game has no folder")?;
        self.install(game_dir, replaced)
            .context("cannot copy Seamless Co-op into the game folder")?;
        let log = File::create(game::log_path(data_dir))?;
        let mut command = Command::new(game_dir.join(SEAMLESS_LAUNCHER));
        command
            .current_dir(game_dir)
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        game::without_console(&mut command);
        match command.spawn() {
            Err(error) if error.raw_os_error() == Some(ELEVATION_REQUIRED) => bail!(
                "{SEAMLESS_LAUNCHER} needs administrator rights. Close this launcher, \
                 right-click it and choose \"Run as administrator\""
            ),
            started => started.with_context(|| format!("cannot start {SEAMLESS_LAUNCHER}")),
        }
    }

    fn install(&self, game_dir: &Path, replaced: &Path) -> Result<()> {
        let own_dir = self.launcher.parent().context("the mod has no folder")?;
        if own_dir.canonicalize()? == game_dir.canonicalize()? {
            return Ok(());
        }
        let folder = game_dir.join(FOLDER);
        let launcher = game_dir.join(SEAMLESS_LAUNCHER);
        if !replaced.exists() {
            let partial = replaced.with_extension("partial");
            fs::create_dir_all(&partial)?;
            if folder.is_dir() {
                copy_folder(&folder, &partial.join(FOLDER))?;
            }
            if launcher.is_file() {
                copy_changed(&launcher, &partial.join(SEAMLESS_LAUNCHER))?;
            }
            fs::rename(&partial, replaced)?;
        }
        copy_folder(&self.folder, &folder)?;
        copy_changed(&self.launcher, &launcher)
    }
}

fn copy_folder(from: &Path, to: &Path) -> Result<()> {
    for entry in WalkDir::new(from) {
        let entry = entry?;
        if entry.file_type().is_file() {
            copy_changed(entry.path(), &to.join(entry.path().strip_prefix(from)?))?;
        }
    }
    Ok(())
}

fn copy_changed(from: &Path, to: &Path) -> Result<()> {
    let new = fs::read(from).with_context(|| format!("cannot read {}", from.display()))?;
    match fs::read(to) {
        Ok(old) if old == new => return Ok(()),
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(error).with_context(|| format!("cannot read {}", to.display()));
        }
        _ => {}
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(to, new).with_context(|| format!("cannot write {}", to.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mods::{HashCache, scan};

    fn write(root: &Path, relative: &str, content: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn read(root: &Path, relative: &str) -> String {
        fs::read_to_string(root.join(relative)).unwrap()
    }

    fn found(root: &Path) -> Option<OwnStart> {
        let storage = scan(&root.join("mods"), &mut HashCache::default()).unwrap();
        OwnStart::find(&storage.mods.iter().collect::<Vec<_>>())
    }

    #[test]
    fn only_a_complete_co_op_alone_starts_itself() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "mods/SeamlessCoop/ersc.dll", "dll");
        assert_eq!(found(root), None);
        write(root, "mods/ersc_launcher.exe", "exe");
        assert!(found(root).is_some());
        write(root, "mods/Armor/parts/x.partsbnd.dcx", "x");
        assert_eq!(found(root), None);
    }

    #[test]
    fn the_mod_is_copied_and_the_first_state_kept() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "mods/Coop/SeamlessCoop/ersc.dll", "new");
        write(root, "mods/Coop/SeamlessCoop/locale/german.json", "{}");
        write(root, "mods/Coop/ersc_launcher.exe", "new exe");
        write(root, "game/SeamlessCoop/ersc.dll", "old");
        write(root, "game/SeamlessCoop/mine.txt", "mine");
        let own = found(root).unwrap();
        let (game, replaced) = (root.join("game"), root.join("replaced"));
        own.install(&game, &replaced).unwrap();
        assert_eq!(read(root, "game/SeamlessCoop/ersc.dll"), "new");
        assert_eq!(read(root, "game/SeamlessCoop/locale/german.json"), "{}");
        assert_eq!(read(root, "game/ersc_launcher.exe"), "new exe");
        assert_eq!(read(root, "game/SeamlessCoop/mine.txt"), "mine");
        assert_eq!(read(root, "replaced/SeamlessCoop/ersc.dll"), "old");

        write(root, "mods/Coop/SeamlessCoop/ersc.dll", "newer");
        own.install(&game, &replaced).unwrap();
        assert_eq!(read(root, "game/SeamlessCoop/ersc.dll"), "newer");
        assert_eq!(read(root, "replaced/SeamlessCoop/ersc.dll"), "old");
    }

    #[test]
    fn a_mod_in_the_game_folder_stays_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "mods/SeamlessCoop/ersc.dll", "dll");
        write(root, "mods/ersc_launcher.exe", "exe");
        let replaced = root.join("replaced");
        found(root)
            .unwrap()
            .install(&root.join("mods"), &replaced)
            .unwrap();
        assert!(!replaced.exists());
    }
}
