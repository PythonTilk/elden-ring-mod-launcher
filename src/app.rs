//! The window.

use std::time::Duration;

use eframe::egui::{
    self, Align, Button, CentralPanel, Color32, Context, CornerRadius, DragValue, Frame, Layout,
    Margin, Panel, Response, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2,
};

use crate::ini::Setting;
use crate::key::ModKind;
use crate::launcher::{Launcher, Notice, SettingRow};
use crate::mods::Scope;
use crate::session::{Check, Fix, Part, Problem};
use crate::theme::{self, DEEP, GOLD, HAZE, MIST, Piece, SCARLET, SHALLOW};

const ME3_DOWNLOAD: &str = "https://github.com/garyttierney/me3/releases/latest";
const NEXUS_MODS: &str = "https://www.nexusmods.com/eldenring/mods/";
const SIDE_WIDTH: f32 = 310.0;

pub struct App {
    launcher: Launcher,
    key_input: String,
    /// Text of a setting while it is being typed.
    editing: Option<Setting>,
    show_password: bool,
    was_focused: bool,
}

/// What the player clicked. Handled after drawing, when nothing is borrowed.
enum Action {
    ChooseStorage,
    OpenFolder(std::path::PathBuf),
    Rescan,
    Unpack,
    UseKey,
    CreateKey,
    Leave,
    Fix(Fix),
    Enable(String, bool),
    SetScope(String, Scope),
    Move(usize, bool),
    Change(Setting),
    Play,
    PlayWithoutMods,
    DismissNotice,
}

impl App {
    pub fn new(ctx: &Context, launcher: Launcher) -> Self {
        theme::install(ctx);
        Self {
            launcher,
            key_input: String::new(),
            editing: None,
            show_password: false,
            was_focused: true,
        }
    }

    pub fn launcher(&self) -> &Launcher {
        &self.launcher
    }

    /// Mods are often added while the launcher is in the background.
    fn rescan_on_return(&mut self, ctx: &Context) {
        let focused = ctx.input(|input| input.viewport().focused.unwrap_or(true));
        if focused && !self.was_focused && !self.launcher.is_running() {
            self.launcher.scan();
        }
        self.was_focused = focused;
    }

    fn handle(&mut self, ctx: &Context, action: Action) {
        let launcher = &mut self.launcher;
        match action {
            Action::ChooseStorage => {
                if let Some(dir) = rfd::FileDialog::new()
                    .set_title("Choose your mod folder")
                    .pick_folder()
                {
                    launcher.set_storage_dir(dir);
                }
            }
            Action::OpenFolder(dir) => launcher.open(dir),
            Action::Rescan => launcher.scan(),
            Action::Unpack => launcher.unpack_archives(),
            Action::UseKey => {
                launcher.use_key(&self.key_input);
                if launcher.session_key().is_some() {
                    self.key_input.clear();
                }
            }
            Action::CreateKey => {
                if let Some(key) = launcher.create_key() {
                    ctx.copy_text(key);
                }
            }
            Action::Leave => launcher.leave_session(),
            Action::Fix(fix) => match fix {
                Fix::ChooseGame => {
                    if let Some(dir) = rfd::FileDialog::new()
                        .set_title("Choose the ELDEN RING folder")
                        .pick_folder()
                    {
                        launcher.set_game_folder(&dir);
                    }
                }
                Fix::GetLoader => launcher.open(ME3_DOWNLOAD),
                Fix::Download(id) => launcher.open(format!("{NEXUS_MODS}{id}?tab=files")),
                Fix::OpenRandomizer => launcher.open_randomizer(),
                Fix::OpenGameFolder => {
                    if let Some(dir) = launcher.game_dir().map(std::path::Path::to_path_buf) {
                        launcher.open(dir);
                    }
                }
            },
            Action::Enable(id, enabled) => {
                launcher.change_choice(&id, |choice| choice.enabled = enabled);
            }
            Action::SetScope(id, scope) => {
                launcher.change_choice(&id, |choice| choice.scope = scope);
            }
            Action::Move(index, earlier) => launcher.move_choice(index, earlier),
            Action::Change(setting) => launcher.change_setting(&setting),
            Action::Play => launcher.play(),
            Action::PlayWithoutMods => launcher.play_without_mods(),
            Action::DismissNotice => launcher.dismiss_notice(),
        }
    }

    fn side(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let checks = self.launcher.checks();
        let known = self.launcher.storage_dir().is_some() && !checks.is_empty();
        let pieces: Vec<Piece> = if known {
            checks.iter().map(piece_of).collect()
        } else {
            vec![Piece::Unknown; 4]
        };
        let whole = pieces.iter().all(|piece| *piece == Piece::Ready);
        let mended = ui
            .ctx()
            .animate_bool_with_time(ui.scope_id().with("ring"), whole, 0.6);

        let size = Vec2::new(ui.available_width(), 250.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        theme::paint_ring(ui.painter(), rect.center(), 96.0, &pieces, mended);
        let missing = checks
            .iter()
            .flat_map(|check| &check.problems)
            .filter(|problem| !problem.only_warning)
            .count();
        let summary = if self.launcher.is_running() {
            "Playing".to_owned()
        } else if self.launcher.busy().is_some() {
            "One moment".to_owned()
        } else if !known {
            "Welcome".to_owned()
        } else {
            match missing {
                0 => "Ready".to_owned(),
                1 => "One thing left".to_owned(),
                n => format!("{n} things left"),
            }
        };
        let label = egui::Label::new(RichText::new(summary).font(theme::display(27.0)));
        ui.place(rect.shrink2(Vec2::new(60.0, 100.0)), label);

        if known {
            for check in checks {
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                    let piece = piece_of(check);
                    if piece == Piece::Ready {
                        ui.painter().circle_filled(dot.center(), 5.0, piece.color());
                    } else {
                        let stroke = Stroke::new(2.0, piece.color());
                        ui.painter().circle_stroke(dot.center(), 4.5, stroke);
                    }
                    ui.label(part_name(check.part));
                    let state = match piece {
                        Piece::Ready => "ready",
                        Piece::Warning => "check this",
                        Piece::Missing => "missing",
                        Piece::Unknown => "",
                    };
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(18.0);
                        ui.label(RichText::new(state).small().color(HAZE));
                    });
                });
            }
        }

        ui.with_layout(Layout::bottom_up(Align::Center), |ui| {
            ui.add_space(6.0);
            let plain = Button::new(RichText::new("Play without mods").color(HAZE)).frame(false);
            if ui
                .add(plain)
                .on_hover_text("Starts the normal game through Steam, with online play")
                .clicked()
            {
                actions.push(Action::PlayWithoutMods);
            }
            let text = if self.launcher.is_running() {
                "Elden Ring is running"
            } else {
                "Play"
            };
            let can_play = self.launcher.can_play();
            let color = if can_play { DEEP } else { HAZE };
            let play = Button::new(RichText::new(text).font(theme::strong(21.0)).color(color))
                .fill(if can_play { GOLD } else { SHALLOW })
                .min_size(Vec2::new(ui.available_width() - 24.0, 50.0));
            if ui.add_enabled(can_play, play).clicked() {
                actions.push(Action::Play);
            }
            if let Some(busy) = self.launcher.busy() {
                ui.label(RichText::new(busy).color(HAZE));
            }
        });
    }

    fn welcome(ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.add_space(60.0);
        ui.label(RichText::new("Choose your mod folder").font(theme::display(36.0)));
        ui.add_space(6.0);
        ui.label(
            "Put the mods you downloaded from Nexus into one folder, as ZIP files or unpacked.\n\
             The launcher reads them from there and leaves your game folder as it is.",
        );
        ui.add_space(12.0);
        if primary(ui, "Choose folder").clicked() {
            actions.push(Action::ChooseStorage);
        }
    }

    fn notice(ui: &mut Ui, notice: &Notice, actions: &mut Vec<Action>) {
        let (text, color) = match notice {
            Notice::Good(text) => (text, GOLD),
            Notice::Bad(text) | Notice::Closed { text, .. } => (text, SCARLET),
        };
        Frame::new()
            .fill(DEEP)
            .stroke(Stroke::new(1.0, color))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                    if ui.button("Close").clicked() {
                        actions.push(Action::DismissNotice);
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| ui.label(text));
                });
            });
        ui.add_space(10.0);
    }

    fn session(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.heading("Play together");
        if self.launcher.session_key().is_some() {
            ui.label(
                "You are using a friend's session key. It decides which shared mods load and how \
                 co-op is set up.",
            );
            ui.horizontal(|ui| {
                if ui.button("Copy the key").clicked() {
                    actions.push(Action::CreateKey);
                }
                if ui
                    .button("Leave session")
                    .on_hover_text("Go back to your own choice of mods")
                    .clicked()
                {
                    actions.push(Action::Leave);
                }
            });
            return;
        }
        ui.label("Got a key from a friend? Paste it, and your setup will match theirs.");
        ui.horizontal(|ui| {
            let input = TextEdit::singleline(&mut self.key_input)
                .hint_text("Session key")
                .desired_width((ui.available_width() - 86.0).max(120.0))
                .margin(Margin::symmetric(10, 6));
            let entered =
                ui.add(input).lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let has_text = !self.key_input.trim().is_empty();
            let clicked = ui.add_enabled(has_text, Button::new("Use key")).clicked();
            if has_text && (clicked || entered) {
                actions.push(Action::UseKey);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Or invite friends to your setup:");
            if ui
                .button("Create key")
                .on_hover_text("Copies a key with your shared mods, co-op settings and password")
                .clicked()
            {
                actions.push(Action::CreateKey);
            }
        });
    }

    fn problems(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let problems: Vec<&Problem> = self
            .launcher
            .checks()
            .iter()
            .flat_map(|check| &check.problems)
            .collect();
        if problems.is_empty() || self.launcher.busy() == Some("Reading your mods") {
            return;
        }
        ui.add_space(20.0);
        ui.heading("Left to do");
        for problem in problems {
            ui.horizontal(|ui| {
                let color = if problem.only_warning { GOLD } else { SCARLET };
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                let stroke = Stroke::new(2.0, color);
                ui.painter().circle_stroke(dot.center(), 4.5, stroke);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if let Some(fix) = &problem.fix
                        && ui.button(fix_name(fix)).clicked()
                    {
                        actions.push(Action::Fix(fix.clone()));
                    }
                    ui.with_layout(
                        Layout::left_to_right(Align::Center).with_main_wrap(true),
                        |ui| {
                            ui.label(&problem.text);
                        },
                    );
                });
            });
        }
    }

    fn mods(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let storage = self.launcher.storage();
        ui.add_space(20.0);
        ui.horizontal(|ui| {
            ui.heading("Mods");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Look again").clicked() {
                    actions.push(Action::Rescan);
                }
                if ui.button("Change folder").clicked() {
                    actions.push(Action::ChooseStorage);
                }
                if let Some(dir) = self.launcher.storage_dir()
                    && ui
                        .button("Open folder")
                        .on_hover_text(dir.display().to_string())
                        .clicked()
                {
                    actions.push(Action::OpenFolder(dir.to_path_buf()));
                }
            });
        });
        if !storage.archives.is_empty() {
            ui.horizontal(|ui| {
                let count = storage.archives.len();
                ui.label(match count {
                    1 => "1 ZIP file is not unpacked yet.".to_owned(),
                    n => format!("{n} ZIP files are not unpacked yet."),
                });
                let idle = self.launcher.busy().is_none();
                if ui.add_enabled(idle, Button::new("Unpack")).clicked() {
                    actions.push(Action::Unpack);
                }
            });
        }
        if !storage.unsupported_archives.is_empty() {
            ui.label(format!(
                "Unpack these yourself, for example with 7-Zip: {}",
                storage.unsupported_archives.join(", ")
            ));
        }
        let choices = self.launcher.choices();
        if choices.is_empty() && self.launcher.busy().is_none() && storage.archives.is_empty() {
            ui.label("There are no mods in this folder yet. Download some and put them in.");
        }
        let count = choices.len();
        for index in 0..count {
            self.mod_row(ui, index, count, actions);
        }
        if count > 1 {
            let hint = "When two mods change the same file, the lower one in the list wins.";
            ui.label(RichText::new(hint).small().color(HAZE));
        }
        if !storage.ignored.is_empty() {
            let hint = format!("No mod found in: {}", storage.ignored.join(", "));
            ui.label(RichText::new(hint).small().color(HAZE));
        }
    }

    fn mod_row(&self, ui: &mut Ui, index: usize, count: usize, actions: &mut Vec<Action>) {
        let choice = &self.launcher.choices()[index];
        let Some(found) = self.launcher.find_mod(&choice.id) else {
            return;
        };
        let following = self.launcher.session_key().is_some();
        let decided_by_key = following && choice.scope == Scope::Everyone;
        let row = |ui: &mut Ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let mut enabled = self.launcher.is_active(&choice.id);
                let name = RichText::new(&found.name).color(if enabled { MIST } else { HAZE });
                let checkbox = egui::Checkbox::new(&mut enabled, name);
                let response = ui
                    .add_enabled(!decided_by_key, checkbox)
                    .on_hover_text(&choice.id)
                    .on_disabled_hover_text("The session key decides this one");
                if response.changed() {
                    actions.push(Action::Enable(choice.id.clone(), enabled));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let last = index + 1 == count;
                    if arrow_button(ui, !following && !last, false).clicked() {
                        actions.push(Action::Move(index, false));
                    }
                    if arrow_button(ui, !following && index > 0, true).clicked() {
                        actions.push(Action::Move(index, true));
                    }
                    if found.kind == ModKind::Other {
                        let (text, other) = match choice.scope {
                            Scope::Everyone => ("Everyone needs it", Scope::OnlyMe),
                            Scope::OnlyMe => ("Only for me", Scope::Everyone),
                        };
                        let hint = "Click to change. Mods that only change looks or sounds can \
                                    stay yours alone. All others must be the same for everyone.";
                        let button = ui.add_enabled(!following, Button::new(text));
                        if button.on_hover_text(hint).clicked() {
                            actions.push(Action::SetScope(choice.id.clone(), other));
                        }
                    }
                    if found.kind == ModKind::Randomizer && ui.button("Open randomizer").clicked() {
                        actions.push(Action::Fix(Fix::OpenRandomizer));
                    }
                });
            });
        };
        Frame::new()
            .fill(if index.is_multiple_of(2) {
                ui.visuals().faint_bg_color
            } else {
                Color32::TRANSPARENT
            })
            .inner_margin(Margin::symmetric(10, 4))
            .show(ui, row);
    }

    fn settings(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let following = self.launcher.session_key().is_some();
        let rows: Vec<SettingRow> = self
            .launcher
            .settings()
            .iter()
            .filter(|row| row.setting.is_shared())
            .cloned()
            .collect();
        if rows.is_empty() {
            return;
        }
        ui.add_space(20.0);
        ui.heading("Co-op settings");
        ui.label(if following {
            "These come from the session key."
        } else {
            "The host's values count for everyone in the session."
        });
        egui::Grid::new("co-op settings")
            .num_columns(2)
            .spacing([28.0, 6.0])
            .show(ui, |ui| {
                for row in rows {
                    let label = ui
                        .label(setting_name(&row.setting))
                        .on_hover_text(&row.help);
                    ui.add_enabled_ui(!following, |ui| {
                        if let Some(value) = self.setting_input(ui, &row, &label) {
                            actions.push(Action::Change(Setting {
                                value,
                                ..row.setting.clone()
                            }));
                        }
                    });
                    ui.end_row();
                }
            });
    }

    /// Draws the input for one setting. Returns a new value to save.
    fn setting_input(&mut self, ui: &mut Ui, row: &SettingRow, label: &Response) -> Option<String> {
        let current = &row.setting.value;
        let help = row.help.to_ascii_lowercase();
        let is_switch = help.contains("0=false") || help.contains("0 = false");
        if is_switch && (current == "0" || current == "1") {
            let mut on = current == "1";
            let response = ui.checkbox(&mut on, "").labelled_by(label.id);
            return response
                .changed()
                .then(|| if on { "1" } else { "0" }.to_owned());
        }
        if row.setting.is_password() {
            return ui
                .horizontal(|ui| {
                    let value = self.text_input(ui, row, label, !self.show_password);
                    ui.checkbox(&mut self.show_password, "Show");
                    value
                })
                .inner;
        }
        if let Ok(mut number) = current.parse::<i32>() {
            let mut input = DragValue::new(&mut number)
                .range(0..=10_000)
                .update_while_editing(false);
            if row.setting.key.ends_with("_scaling") {
                input = input.suffix(" %");
            }
            let response = ui.add(input).labelled_by(label.id);
            return response.changed().then(|| number.to_string());
        }
        self.text_input(ui, row, label, false)
    }

    /// Saves when the player leaves the field, not on every letter.
    fn text_input(
        &mut self,
        ui: &mut Ui,
        row: &SettingRow,
        label: &Response,
        hidden: bool,
    ) -> Option<String> {
        let same = |edit: &&mut Setting| edit.key == row.setting.key;
        let mut value = self
            .editing
            .as_mut()
            .filter(same)
            .map_or_else(|| row.setting.value.clone(), |edit| edit.value.clone());
        let input = TextEdit::singleline(&mut value)
            .password(hidden)
            .desired_width(220.0)
            .margin(Margin::symmetric(8, 5));
        let response = ui.add(input).labelled_by(label.id);
        if response.changed() {
            self.editing = Some(Setting {
                value: value.clone(),
                ..row.setting.clone()
            });
        }
        if response.lost_focus() && self.editing.take().is_some() && value != row.setting.value {
            return Some(value.trim().to_owned());
        }
        None
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

impl App {
    /// Draws one frame.
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.rescan_on_return(&ctx);
        if self.launcher.poll() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        let mut actions = Vec::new();
        Panel::left("side")
            .exact_size(SIDE_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().fill(DEEP).inner_margin(Margin::same(12)))
            .show(ui, |ui| self.side(ui, &mut actions));
        CentralPanel::default()
            .frame(Frame::new().fill(theme::LAKE).inner_margin(Margin::ZERO))
            .show(ui, |ui| {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    Frame::new().inner_margin(Margin::same(26)).show(ui, |ui| {
                        if let Some(notice) = self.launcher.notice().cloned() {
                            Self::notice(ui, &notice, &mut actions);
                        }
                        if self.launcher.storage_dir().is_none() {
                            Self::welcome(ui, &mut actions);
                            return;
                        }
                        self.session(ui, &mut actions);
                        self.problems(ui, &mut actions);
                        self.mods(ui, &mut actions);
                        self.settings(ui, &mut actions);
                    });
                });
            });
        for action in actions {
            self.handle(&ctx, action);
            ctx.request_repaint();
        }
    }
}

/// A button for the one thing to do next.
fn primary(ui: &mut Ui, text: &str) -> Response {
    let text = RichText::new(text).font(theme::strong(19.0)).color(DEEP);
    ui.add(
        Button::new(text)
            .fill(GOLD)
            .min_size(Vec2::new(160.0, 42.0)),
    )
}

/// Moves a mod in the load order. The arrow is drawn, as the font has none.
fn arrow_button(ui: &mut Ui, enabled: bool, up: bool) -> Response {
    let name = if up { "Load earlier" } else { "Load later" };
    let button = Button::new("").min_size(Vec2::splat(30.0));
    let response = ui.add_enabled(enabled, button);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, name));
    let half = Vec2::new(5.5, if up { -3.5 } else { 3.5 });
    let center = response.rect.center();
    let points = vec![
        center - half,
        center + Vec2::new(half.x, -half.y),
        center + Vec2::new(0.0, half.y),
    ];
    let color = if enabled {
        MIST
    } else {
        HAZE.gamma_multiply(0.4)
    };
    ui.painter()
        .add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
    response.on_hover_text(name)
}

fn piece_of(check: &Check) -> Piece {
    if check.is_ok() {
        Piece::Ready
    } else if check.problems.iter().all(|problem| problem.only_warning) {
        Piece::Warning
    } else {
        Piece::Missing
    }
}

fn part_name(part: Part) -> &'static str {
    match part {
        Part::Game => "Elden Ring",
        Part::Loader => "Mod loader (me3)",
        Part::Mods => "Mods",
        Part::Settings => "Co-op settings",
        Part::Randomizer => "Randomizer run",
    }
}

fn fix_name(fix: &Fix) -> &'static str {
    match fix {
        Fix::ChooseGame => "Choose game folder",
        Fix::GetLoader => "Download me3",
        Fix::Download(_) => "Open on Nexus",
        Fix::OpenRandomizer => "Open randomizer",
        Fix::OpenGameFolder => "Open game folder",
    }
}

fn setting_name(setting: &Setting) -> String {
    if setting.is_password() {
        return "Co-op password".to_owned();
    }
    let words = setting.key.replace('_', " ");
    let mut chars = words.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().to_string() + chars.as_str())
        .unwrap_or_default()
}
