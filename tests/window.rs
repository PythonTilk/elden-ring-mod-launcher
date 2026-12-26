//! Drives the real window with two players who share a session key.

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use eframe::egui::{self, OutputCommand};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use elden_ring_mod_launcher::app::App;
use elden_ring_mod_launcher::launcher::{Launcher, Preferences};

const INI: &str = "[GAMEPLAY]\n; Invaders. 0=FALSE 1=TRUE\nallow_invaders = 1\n[SCALING]\n\
; Enemy health (%)\nenemy_health_scaling = 35\n[PASSWORD]\n; Session password\ncooppassword = \n";

fn write(root: &Path, relative: &str, content: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn player(root: &Path, ini: &str) -> Harness<'static, App> {
    write(root, "mods/Coop/SeamlessCoop/ersc.dll", "v1");
    write(root, "mods/Coop/SeamlessCoop/ersc_settings.ini", ini);
    write(root, "game/eldenring.exe", "game");
    let preferences = Preferences {
        storage: Some(root.join("mods")),
        game_exe: Some(root.join("game/eldenring.exe")),
        ..Preferences::default()
    };
    write(
        root,
        "data/settings.json",
        &serde_json::to_string(&preferences).unwrap(),
    );
    open_window(root)
}

fn open_window(root: &Path) -> Harness<'static, App> {
    let data = root.join("data");
    let mut harness = Harness::builder()
        .with_size(egui::vec2(1040.0, 1200.0))
        .build_eframe(move |cc| App::new(&cc.egui_ctx, Launcher::new(data)));
    settle(&mut harness);
    harness
}

/// Waits until the background work is done.
fn settle(harness: &mut Harness<'static, App>) {
    let start = Instant::now();
    loop {
        harness.run_steps(2);
        if harness.state().launcher().busy().is_none() {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "scan hangs");
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.run_steps(2);
}

fn ini(root: &Path) -> String {
    fs::read_to_string(root.join("mods/Coop/SeamlessCoop/ersc_settings.ini")).unwrap()
}

#[test]
fn a_key_from_one_window_sets_up_the_other() {
    let host_dir = tempfile::tempdir().unwrap();
    let mut host = player(host_dir.path(), &INI.replace("35", "80"));
    host.get_by_label("Create key").click();
    host.step();
    let key = host
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|command| match command {
            OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
        .expect("the key is copied");

    let guest_dir = tempfile::tempdir().unwrap();
    let mut guest = player(guest_dir.path(), INI);
    let input = guest.get_by_role(egui::accesskit::Role::TextInput);
    input.focus();
    guest.step();
    guest.event(egui::Event::Paste(key));
    guest.run_steps(2);
    guest.get_by_label("Use key").click();
    guest.run_steps(3);

    assert_eq!(ini(guest_dir.path()), ini(host_dir.path()));
    assert!(ini(guest_dir.path()).contains("enemy_health_scaling = 80"));
    guest.get_by_label("Leave session");

    // The session survives a restart of the launcher.
    drop(guest);
    let mut again = open_window(guest_dir.path());
    again.get_by_label("Leave session").click();
    again.run_steps(3);
    again.get_by_label("Create key");
}

#[test]
fn a_wrong_key_is_explained_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = player(dir.path(), INI);
    window.get_by_role(egui::accesskit::Role::TextInput).focus();
    window.step();
    window.event(egui::Event::Paste("not a key".to_owned()));
    window.run_steps(2);
    window.get_by_label("Use key").click();
    window.run_steps(3);
    window.get_by_label_contains("This is not a session key");
    assert_eq!(ini(dir.path()), INI);
}

#[test]
fn a_new_player_is_asked_for_the_mod_folder() {
    let dir = tempfile::tempdir().unwrap();
    let window = open_window(dir.path());
    window.get_by_label("Choose folder");
    assert!(window.query_by_label("Create key").is_none());
}
