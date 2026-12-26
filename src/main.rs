#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::ViewportBuilder;
use elden_ring_mod_launcher::app::App;
use elden_ring_mod_launcher::launcher::Launcher;

const TITLE: &str = "Elden Ring Mod Launcher";

fn main() -> eframe::Result {
    let data_dir = directories::ProjectDirs::from("", "", "elden-ring-mod-launcher").map_or_else(
        || std::env::temp_dir().join("elden-ring-mod-launcher"),
        |dirs| dirs.data_local_dir().to_path_buf(),
    );
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1040.0, 740.0])
            .with_min_inner_size([820.0, 560.0])
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))
                    .expect("the bundled icon is a valid PNG"),
            ),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        options,
        Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx, Launcher::new(data_dir))))),
    )
}
