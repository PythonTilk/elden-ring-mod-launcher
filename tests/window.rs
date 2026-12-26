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
        .with_size(egui::vec2(1180.0, 760.0))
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

fn copied(harness: &Harness<'static, App>) -> Option<String> {
    let commands = &harness.output().platform_output.commands;
    commands.iter().find_map(|command| match command {
        OutputCommand::CopyText(text) => Some(text.clone()),
        _ => None,
    })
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
    let key = copied(&host).expect("the key is copied");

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

#[test]
fn the_report_is_copied_without_the_password() {
    let dir = tempfile::tempdir().unwrap();
    let ini = INI.replace("cooppassword = ", "cooppassword = open sesame");
    let mut window = player(dir.path(), &ini);
    window.get_by_label("Copy report").click();
    let start = Instant::now();
    let report = loop {
        window.step();
        if let Some(text) = copied(&window) {
            break text;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "no report");
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(report.contains("[on] Seamless Co-op"), "{report}");
    assert!(!report.contains("sesame"), "{report}");
    assert!(dir.path().join("data/report.txt").is_file());
}

#[test]
fn a_missing_co_op_dll_is_explained() {
    let dir = tempfile::tempdir().unwrap();
    drop(player(dir.path(), INI));
    fs::remove_file(dir.path().join("mods/Coop/SeamlessCoop/ersc.dll")).unwrap();
    let window = open_window(dir.path());
    window.get_by_label_contains("ersc.dll is missing (Coop)");
    window.get_by_label("Open on Nexus");
}

#[test]
fn switches_change_mods_and_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut window = player(dir.path(), INI);
    window.get_by_label("Settings").click();
    window.run_steps(3);
    window
        .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Allow invaders")
        .click();
    window.run_steps(3);
    assert!(ini(dir.path()).contains("allow_invaders = 0"));

    window.get_by_label("Mods").click();
    window.run_steps(3);
    window
        .get_by_role_and_label(egui::accesskit::Role::CheckBox, "Seamless Co-op")
        .click();
    window.run_steps(3);
    window.get_by_label("No mod is turned on");
}

/// Stands in for the real programs: a launcher that starts a short game.
#[cfg(unix)]
#[test]
fn co_op_alone_starts_with_its_own_launcher() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let ini = INI.replace("cooppassword = ", "cooppassword = open sesame");
    drop(player(dir.path(), &ini));
    let game = dir.path().join("game/eldenring.exe");
    fs::copy("/bin/sleep", &game).unwrap();
    let launcher = "mods/Coop/ersc_launcher.exe";
    write(
        dir.path(),
        launcher,
        "#!/bin/sh\ntest -f SeamlessCoop/ersc.dll || exit 1\n./eldenring.exe 3 &\n",
    );
    let all = fs::Permissions::from_mode(0o755);
    fs::set_permissions(dir.path().join(launcher), all.clone()).unwrap();
    // The copy in the game folder is only made once Play is clicked.
    write(dir.path(), "game/ersc_launcher.exe", "");
    fs::set_permissions(dir.path().join("game/ersc_launcher.exe"), all).unwrap();

    let mut window = open_window(dir.path());
    assert!(window.query_by_label("me3").is_none(), "me3 is not needed");
    window.get_by_label("Play").click();
    let start = Instant::now();
    while window
        .query_by_label_contains("The game closed after")
        .is_none()
    {
        assert!(start.elapsed() < Duration::from_secs(20), "no verdict");
        std::thread::sleep(Duration::from_millis(50));
        window.step();
    }
    let copied = dir.path().join("game/SeamlessCoop/ersc_settings.ini");
    assert!(fs::read_to_string(copied).unwrap().contains("open sesame"));
}
