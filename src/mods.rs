//! Finding out what is in the mod storage folder.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::key::{Fingerprint, ModKind, SharedMod};
use crate::randomizer;

pub const SEAMLESS_DLL: &str = "ersc.dll";
pub const SEAMLESS_INI: &str = "ersc_settings.ini";
pub const SEAMLESS_LAUNCHER: &str = "ersc_launcher.exe";
/// The id of Seamless Co-op when it lies in the game folder, where its own
/// instructions put it.
pub const IN_GAME_FOLDER: &str = "SeamlessCoop in the game folder";
const REGULATION: &str = "regulation.bin";
pub const SEAMLESS_NEXUS_ID: u32 = 510;
const RANDOMIZER_NEXUS_ID: u32 = 428;
const SEARCH_DEPTH: usize = 4;

/// Folders the game loads files from.
const GAME_DIRS: [&str; 21] = [
    "action",
    "asset",
    "chr",
    "cutscene",
    "event",
    "expression",
    "facegen",
    "font",
    "map",
    "material",
    "menu",
    "movie",
    "msg",
    "other",
    "param",
    "parts",
    "script",
    "sd",
    "sfx",
    "shader",
    "sound",
];
/// Game folders that only change what one player sees or hears.
const COSMETIC_DIRS: [&str; 12] = [
    "asset",
    "chr",
    "expression",
    "facegen",
    "font",
    "material",
    "menu",
    "movie",
    "parts",
    "sd",
    "sfx",
    "shader",
];
/// DLLs that belong to mod loaders bundled with some mods.
const LOADER_DLLS: [&str; 6] = [
    "modengine2.dll",
    "me3_mod_host.dll",
    "dinput8.dll",
    "lua.dll",
    "steam_api64.dll",
    "scylla_hide.dll",
];

/// Whether a mod has to match between players.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Scope {
    Everyone,
    OnlyMe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mod {
    /// Folder name inside the storage folder; stable between scans.
    pub id: String,
    pub name: String,
    pub kind: ModKind,
    pub nexus_id: Option<u32>,
    /// Folder with game files that replace the originals.
    pub package: Option<PathBuf>,
    pub natives: Vec<PathBuf>,
    pub has_regulation: bool,
    pub default_scope: Scope,
    pub fingerprint: Fingerprint,
}

impl Mod {
    pub fn to_shared(&self) -> SharedMod {
        SharedMod {
            name: self.name.chars().take(60).collect(),
            kind: self.kind,
            nexus_id: self.nexus_id,
            fingerprint: self.fingerprint,
        }
    }

    /// Where Seamless Co-op keeps its settings: next to its DLL.
    pub fn seamless_ini(&self) -> Option<PathBuf> {
        if self.kind != ModKind::SeamlessCoop {
            return None;
        }
        Some(self.natives.first()?.with_file_name(SEAMLESS_INI))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Storage {
    pub mods: Vec<Mod>,
    /// ZIP files that have not been unpacked yet.
    pub archives: Vec<PathBuf>,
    /// 7z and RAR files, which the player has to unpack.
    pub unsupported_archives: Vec<String>,
    /// Folders in which no mod was found.
    pub ignored: Vec<String>,
    /// Folders with parts of Seamless Co-op, but without the DLL that does the
    /// work. Antivirus programs are known to remove it.
    pub co_op_without_dll: Vec<String>,
}

pub fn scan(storage: &Path, hashes: &mut HashCache) -> Result<Storage> {
    let mut entries: Vec<_> = fs::read_dir(storage)
        .with_context(|| format!("cannot open the mod folder {}", storage.display()))?
        .collect::<io::Result<_>>()?;
    entries.sort_by_key(|entry| entry.file_name().to_ascii_lowercase());

    let mut found = Storage::default();
    // Some players pick the folder of one mod instead of the one around it.
    let own_name = storage.file_name().unwrap_or(storage.as_os_str());
    let own_name = own_name.to_string_lossy();
    if storage.join(randomizer::EXE).is_file() {
        inspect(storage, &own_name, hashes, &mut found)?;
        return Ok(found);
    }
    let loose_dll = storage.join(SEAMLESS_DLL);
    if loose_dll.is_file() {
        found.mods.push(seamless(&own_name, loose_dll, hashes)?);
    }
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            inspect(&path, &name, hashes, &mut found)?;
            continue;
        }
        match extension(&path).as_str() {
            "zip" if !path.with_extension("").is_dir() => found.archives.push(path),
            "7z" | "rar" if !path.with_extension("").is_dir() => {
                found.unsupported_archives.push(name);
            }
            "exe" if file_name_is(&path, SEAMLESS_LAUNCHER) => found.co_op_without_dll.push(name),
            _ => {}
        }
    }
    if found.has_co_op() {
        found.co_op_without_dll.clear();
    }
    Ok(found)
}

impl Storage {
    fn has_co_op(&self) -> bool {
        self.mods.iter().any(|m| m.kind == ModKind::SeamlessCoop)
    }
}

/// Adds Seamless Co-op from the game folder if the mod folder has none.
pub fn add_co_op_from_game(
    storage: &mut Storage,
    game_dir: &Path,
    hashes: &mut HashCache,
) -> Result<()> {
    let dll = game_dir.join("SeamlessCoop").join(SEAMLESS_DLL);
    if !storage.has_co_op() && dll.is_file() {
        storage.mods.push(seamless(IN_GAME_FOLDER, dll, hashes)?);
        storage.co_op_without_dll.clear();
    }
    Ok(())
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

fn file_name_is(path: &Path, expected: &str) -> bool {
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(expected))
}

fn seamless(id: &str, dll: PathBuf, hashes: &mut HashCache) -> Result<Mod> {
    Ok(Mod {
        id: id.to_owned(),
        name: "Seamless Co-op".to_owned(),
        kind: ModKind::SeamlessCoop,
        nexus_id: Some(SEAMLESS_NEXUS_ID),
        fingerprint: hashes.of_files(&[("ersc.dll".to_owned(), dll.clone())])?,
        package: None,
        natives: vec![dll],
        has_regulation: false,
        default_scope: Scope::Everyone,
    })
}

/// Adds what is in this folder to `found`.
fn inspect(folder: &Path, id: &str, hashes: &mut HashCache, found: &mut Storage) -> Result<()> {
    // Breadth first, so the outermost match wins.
    let mut entries: Vec<_> = WalkDir::new(folder)
        .max_depth(SEARCH_DEPTH)
        .sort_by_file_name()
        .into_iter()
        .filter_map(Result::ok)
        .map(|entry| (entry.depth(), entry.file_type().is_dir(), entry.into_path()))
        .collect();
    entries.sort_by_key(|(depth, ..)| *depth);
    let find_file = |name: &str| {
        entries
            .iter()
            .find(|(_, is_dir, path)| !is_dir && file_name_is(path, name))
            .map(|(.., path)| path.clone())
    };
    let nexus = parse_nexus_name(id);

    // Some players keep Seamless Co-op inside the randomizer's folder.
    let co_op = find_file(SEAMLESS_DLL);
    if let Some(dll) = &co_op {
        found.mods.push(seamless(id, dll.clone(), hashes)?);
    }
    if let Some(exe) = find_file(randomizer::EXE) {
        let root = exe.parent().unwrap_or(folder).to_path_buf();
        let program_files = [randomizer::EXE, "RandomizerCommon.dll"]
            .map(|name| (name.to_ascii_lowercase(), root.join(name)))
            .into_iter()
            .filter(|(_, path)| path.is_file())
            .collect::<Vec<_>>();
        found.mods.push(Mod {
            id: if co_op.is_some() {
                format!("{id} (randomizer)")
            } else {
                id.to_owned()
            },
            name: "Item and Enemy Randomizer".to_owned(),
            kind: ModKind::Randomizer,
            nexus_id: Some(RANDOMIZER_NEXUS_ID),
            fingerprint: hashes.of_files(&program_files)?,
            has_regulation: root.join(REGULATION).is_file(),
            natives: randomizer_natives(&root),
            package: Some(root),
            default_scope: Scope::Everyone,
        });
        return Ok(());
    }
    if co_op.is_some() {
        return Ok(());
    }
    if find_file(SEAMLESS_LAUNCHER)
        .or_else(|| find_file(SEAMLESS_INI))
        .is_some()
    {
        found.co_op_without_dll.push(id.to_owned());
        return Ok(());
    }

    let package = entries
        .iter()
        .filter(|(depth, is_dir, _)| *is_dir && *depth < SEARCH_DEPTH)
        .map(|(.., path)| path)
        .find(|path| is_package(path))
        .cloned();
    let natives: Vec<PathBuf> = entries
        .iter()
        .filter(|(_, is_dir, path)| !is_dir && extension(path) == "dll")
        .map(|(.., path)| path.clone())
        .filter(|path| !is_loader_file(folder, path))
        .collect();
    if package.is_none() && natives.is_empty() {
        found.ignored.push(id.to_owned());
        return Ok(());
    }

    let mut files = Vec::new();
    let mut cosmetic = natives.is_empty();
    if let Some(package) = &package {
        for (relative, path) in game_files(package)? {
            let top = relative.split('/').next().unwrap_or_default();
            cosmetic &= COSMETIC_DIRS.contains(&top);
            files.push((relative, path));
        }
    }
    for native in &natives {
        let name = native.file_name().unwrap_or_default().to_string_lossy();
        files.push((format!("dll:{}", name.to_lowercase()), native.clone()));
    }
    found.mods.push(Mod {
        id: id.to_owned(),
        name: nexus.name,
        kind: ModKind::Other,
        nexus_id: nexus.id,
        fingerprint: hashes.of_files(&files)?,
        has_regulation: package
            .as_ref()
            .is_some_and(|path| path.join(REGULATION).is_file()),
        package,
        natives,
        default_scope: if cosmetic {
            Scope::OnlyMe
        } else {
            Scope::Everyone
        },
    });
    Ok(())
}

/// The randomizer's own launch button loads these two as well.
fn randomizer_natives(root: &Path) -> Vec<PathBuf> {
    let Some(run) = randomizer::last_run(root) else {
        return Vec::new();
    };
    [
        ("crashfix", "RandomizerCrashFix.dll"),
        ("helper", "RandomizerHelper.dll"),
    ]
    .into_iter()
    .filter(|(option, _)| run.has(option))
    .map(|(_, dll)| root.join("dll").join(dll))
    .filter(|path| path.is_file())
    .collect()
}

fn is_package(folder: &Path) -> bool {
    let Ok(entries) = fs::read_dir(folder) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if entry.path().is_dir() {
            GAME_DIRS.contains(&name.as_str())
        } else {
            name == REGULATION
        }
    })
}

fn is_loader_file(mod_folder: &Path, dll: &Path) -> bool {
    let known = dll
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| LOADER_DLLS.contains(&name.to_ascii_lowercase().as_str()));
    let inside_loader = dll
        .strip_prefix(mod_folder)
        .unwrap_or(dll)
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .any(|part| {
            let part = part.as_os_str().to_string_lossy().to_ascii_lowercase();
            part == "modengine2" || part == "me3"
        });
    known || inside_loader
}

/// Files of a package the game can load, as lowercase `/`-separated paths.
/// Readmes and other extras are left out, as they do not affect the game.
fn game_files(package: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    for entry in WalkDir::new(package).min_depth(1).sort_by_file_name() {
        let entry = entry?;
        if !entry.file_type().is_file() {
            continue;
        }
        let relative = entry
            .path()
            .strip_prefix(package)?
            .components()
            .map(|part| part.as_os_str().to_string_lossy().to_lowercase())
            .collect::<Vec<_>>()
            .join("/");
        let relevant = match relative.split_once('/') {
            Some((top, _)) => GAME_DIRS.contains(&top),
            None => relative == REGULATION,
        };
        if relevant {
            files.push((relative, entry.into_path()));
        }
    }
    Ok(files)
}

struct NexusName {
    name: String,
    id: Option<u32>,
}

/// Nexus names downloads `Name-<mod id>-<version, dashed>-<unix time>`.
fn parse_nexus_name(folder: &str) -> NexusName {
    let parts: Vec<&str> = folder.split('-').collect();
    let is_number = |part: &&str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let timestamp = parts
        .last()
        .filter(|last| is_number(last) && last.len() >= 10);
    if timestamp.is_some() {
        // The name may contain dashes itself, and versions may contain letters,
        // so take the first number that follows the name.
        let id_at = (1..parts.len() - 1).find(|&i| is_number(&parts[i]));
        if let Some((at, id)) = id_at.and_then(|at| Some((at, parts[at].parse().ok()?))) {
            return NexusName {
                name: parts[..at].join("-").trim().to_owned(),
                id: Some(id),
            };
        }
    }
    NexusName {
        name: folder.trim().to_owned(),
        id: None,
    }
}

/// Remembers file hashes, so multi-gigabyte mods are only read once.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct HashCache {
    files: HashMap<PathBuf, CachedHash>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct CachedHash {
    len: u64,
    modified: u128,
    hash: [u8; 32],
}

impl HashCache {
    fn of_file(&mut self, path: &Path) -> Result<[u8; 32]> {
        let meta = fs::metadata(path)?;
        let modified = meta
            .modified()?
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos());
        if let Some(cached) = self.files.get(path)
            && cached.len == meta.len()
            && cached.modified == modified
        {
            return Ok(cached.hash);
        }
        let mut hasher = blake3::Hasher::new();
        hasher
            .update_reader(File::open(path)?)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let hash = *hasher.finalize().as_bytes();
        self.files.insert(
            path.to_path_buf(),
            CachedHash {
                len: meta.len(),
                modified,
                hash,
            },
        );
        Ok(hash)
    }

    /// A fingerprint over names and contents, independent of the given order.
    pub fn of_files(&mut self, files: &[(String, PathBuf)]) -> Result<Fingerprint> {
        let mut sorted: Vec<_> = files.iter().collect();
        sorted.sort();
        let mut hasher = blake3::Hasher::new();
        for (name, path) in sorted {
            hasher.update(&(name.len() as u64).to_le_bytes());
            hasher.update(name.as_bytes());
            hasher.update(&self.of_file(path)?);
        }
        let mut short = [0; 16];
        hasher.finalize_xof().fill(&mut short);
        Ok(Fingerprint(short))
    }
}

/// Unpacks a ZIP into a folder of the same name next to it.
pub fn unpack(archive: &Path) -> Result<PathBuf> {
    let target = archive.with_extension("");
    if target.exists() {
        bail!("{} already exists", target.display());
    }
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    // Unpack under a hidden name first, so a failure leaves no half a mod.
    let partial = archive.with_file_name(format!(".unpacking-{name}"));
    if partial.exists() {
        fs::remove_dir_all(&partial)?;
    }
    let result = (|| -> Result<()> {
        let mut zip = zip::ZipArchive::new(File::open(archive)?)?;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index)?;
            // `enclosed_name` refuses paths that would leave the folder.
            let relative = entry
                .enclosed_name()
                .context("the file contains an unsafe path")?;
            let path = partial.join(relative);
            if entry.is_dir() {
                fs::create_dir_all(&path)?;
                continue;
            }
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            io::copy(&mut entry, &mut File::create(&path)?)?;
        }
        fs::rename(&partial, &target)?;
        Ok(())
    })();
    if result.is_err() && partial.exists() {
        // The original error matters more than a failed clean-up.
        let _ = fs::remove_dir_all(&partial);
    }
    result.with_context(|| format!("cannot unpack {}", archive.display()))?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write(root: &Path, relative: &str, content: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn scan_dir(root: &Path) -> Storage {
        scan(root, &mut HashCache::default()).unwrap()
    }

    #[test]
    fn recognises_each_kind_of_mod() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "a coop/SeamlessCoop/ersc.dll", "dll");
        write(root, "a coop/ersc_launcher.exe", "exe");
        write(root, "b random/randomizer/EldenRingRandomizer.exe", "exe");
        write(root, "c Armor-77-1-0-1700000000/mod/parts/am.dcx", "x");
        write(root, "d Overhaul/mod/regulation.bin", "x");
        write(root, "d Overhaul/modengine2/bin/other.dll", "x");
        write(root, "d Overhaul/mod/dll/extra.dll", "x");
        write(root, "e notes/readme.txt", "x");

        let found = scan_dir(root);
        let summary: Vec<_> = found
            .mods
            .iter()
            .map(|m| (m.name.as_str(), m.kind, m.default_scope, m.natives.len()))
            .collect();
        assert_eq!(
            summary,
            [
                ("Seamless Co-op", ModKind::SeamlessCoop, Scope::Everyone, 1),
                (
                    "Item and Enemy Randomizer",
                    ModKind::Randomizer,
                    Scope::Everyone,
                    0
                ),
                ("c Armor", ModKind::Other, Scope::OnlyMe, 0),
                ("d Overhaul", ModKind::Other, Scope::Everyone, 1),
            ]
        );
        assert_eq!(found.mods[2].nexus_id, Some(77));
        assert_eq!(
            found.mods[3].package.as_deref(),
            Some(root.join("d Overhaul/mod").as_path())
        );
        assert!(found.mods[3].has_regulation);
        assert_eq!(found.ignored, ["e notes"]);
    }

    #[test]
    fn a_co_op_folder_without_its_dll_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "Coop/ersc_launcher.exe", "exe");
        write(root, "Coop/SeamlessCoop/ersc_settings.ini", "x");
        let found = scan_dir(root);
        assert_eq!(found.mods, []);
        assert_eq!(found.co_op_without_dll, ["Coop"]);
        assert_eq!(found.ignored, Vec::<String>::new());

        // Loose files count as well, as do both parts in separate places.
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "ersc_launcher.exe", "exe");
        assert_eq!(scan_dir(dir.path()).co_op_without_dll.len(), 1);
        write(dir.path(), "SeamlessCoop/ersc.dll", "dll");
        let found = scan_dir(dir.path());
        assert_eq!(found.mods.len(), 1);
        assert_eq!(found.co_op_without_dll, Vec::<String>::new());
    }

    #[test]
    fn co_op_inside_the_randomizer_folder_does_not_hide_the_randomizer() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "randomizer/EldenRingRandomizer.exe", "exe");
        write(dir.path(), "randomizer/SeamlessCoop/ersc.dll", "dll");
        let kinds: Vec<_> = scan_dir(dir.path()).mods.iter().map(|m| m.kind).collect();
        assert_eq!(kinds, [ModKind::SeamlessCoop, ModKind::Randomizer]);
    }

    #[test]
    fn the_chosen_folder_may_be_the_mod_itself() {
        for file in ["ersc.dll", "EldenRingRandomizer.exe"] {
            let dir = tempfile::tempdir().unwrap();
            write(dir.path(), file, "x");
            write(dir.path(), "dll/readme.txt", "x");
            assert_eq!(scan_dir(dir.path()).mods.len(), 1, "{file}");
        }
    }

    #[test]
    fn co_op_installed_in_the_game_folder_is_found() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "Game/ersc_launcher.exe", "exe");
        write(dir.path(), "Game/SeamlessCoop/ersc.dll", "dll");
        let mut storage = Storage::default();
        let game = dir.path().join("Game");
        add_co_op_from_game(&mut storage, &game, &mut HashCache::default()).unwrap();
        assert_eq!(storage.mods.len(), 1);
        assert_eq!(storage.mods[0].id, IN_GAME_FOLDER);

        // The player's own mod folder comes first.
        add_co_op_from_game(&mut storage, &game, &mut HashCache::default()).unwrap();
        assert_eq!(storage.mods.len(), 1);
    }

    #[test]
    fn fingerprint_ignores_folder_name_and_readme_but_not_content() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "one/regulation.bin", "x");
        write(dir.path(), "one/readme.txt", "hello");
        write(dir.path(), "two/Mod/regulation.bin", "x");
        write(dir.path(), "three/regulation.bin", "y");
        let mods = scan_dir(dir.path()).mods;
        let of = |id: &str| mods.iter().find(|m| m.id == id).unwrap().fingerprint;
        assert_eq!(of("one"), of("two"));
        assert_ne!(of("one"), of("three"));
    }

    #[test]
    fn nexus_names_are_understood() {
        let parse = |name| {
            let found = parse_nexus_name(name);
            (found.name, found.id)
        };
        assert_eq!(
            parse("Seamless Co-op (v1.9.5)-510-1-9-5-1745000000"),
            ("Seamless Co-op (v1.9.5)".to_owned(), Some(510))
        );
        assert_eq!(parse("my-mod-2"), ("my-mod-2".to_owned(), None));
    }

    #[test]
    fn hash_cache_notices_changes() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "m/regulation.bin", "x");
        let mut cache = HashCache::default();
        let first = scan(dir.path(), &mut cache).unwrap().mods[0].fingerprint;
        write(dir.path(), "m/regulation.bin", "longer");
        let second = scan(dir.path(), &mut cache).unwrap().mods[0].fingerprint;
        assert_ne!(first, second);
    }

    fn zip_with(path: &Path, name: &str) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"x").unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn zips_are_offered_until_unpacked() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("Mod.zip");
        zip_with(&archive, "parts/a.dcx");
        assert_eq!(
            scan_dir(dir.path()).archives,
            std::slice::from_ref(&archive)
        );
        unpack(&archive).unwrap();
        let found = scan_dir(dir.path());
        assert_eq!(found.archives, Vec::<PathBuf>::new());
        assert_eq!(found.mods.len(), 1);
    }

    #[test]
    fn unpacking_never_leaves_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let storage = dir.path().join("mods");
        fs::create_dir(&storage).unwrap();
        let archive = storage.join("Evil.zip");
        zip_with(&archive, "../evil.txt");
        assert!(unpack(&archive).is_err());
        assert!(!dir.path().join("evil.txt").exists());
        assert_eq!(fs::read_dir(&storage).unwrap().count(), 1);
    }
}
