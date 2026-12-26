//! The window.

use std::time::Duration;

use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, Color32, Context, CornerRadius, DragValue, Frame,
    Label, Layout, Margin, Rect, Response, RichText, ScrollArea, Sense, Stroke, StrokeKind,
    TextEdit, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};

use crate::ini::Setting;
use crate::key::ModKind;
use crate::launcher::{Launcher, Notice, SettingRow};
use crate::mods::Scope;
use crate::scene::{self, Piece, Scene};
use crate::session::{Check, Fix, Part, Problem};
use crate::theme::{self, CONTROL, DEEP, GLASS, GOLD, HAZE, LINE, MIST, RAISED, SCARLET};

const ME3_DOWNLOAD: &str = "https://github.com/garyttierney/me3/releases/latest";
const NEXUS_MODS: &str = "https://www.nexusmods.com/eldenring/mods/";
const PANEL_WIDTH: f32 = 480.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Together,
    Mods,
    Settings,
}

pub struct App {
    launcher: Launcher,
    scene: Scene,
    tab: Tab,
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
    OpenLogs,
    CopyReport,
    SetCompatible(bool),
    PlayCompatible,
}

impl App {
    pub fn new(ctx: &Context, launcher: Launcher) -> Self {
        theme::install(ctx);
        Self {
            launcher,
            scene: Scene::load(ctx),
            tab: Tab::Together,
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
            Action::OpenLogs => {
                let dir = launcher.data_dir().to_path_buf();
                launcher.open(dir);
            }
            Action::CopyReport => launcher.collect_report(),
            Action::SetCompatible(on) => launcher.set_compatible(on),
            Action::PlayCompatible => {
                launcher.set_compatible(true);
                launcher.play();
            }
        }
    }

    fn pieces(&self) -> Option<Vec<Piece>> {
        let checks = self.launcher.checks();
        (self.launcher.storage_dir().is_some() && !checks.is_empty())
            .then(|| checks.iter().map(piece_of).collect())
    }

    /// The word inside the ring.
    fn summary(&self) -> String {
        if self.launcher.is_running() {
            return "Playing".to_owned();
        }
        if self.launcher.busy().is_some() {
            return "One moment".to_owned();
        }
        if self.launcher.storage_dir().is_none() {
            return "Welcome".to_owned();
        }
        let missing = self
            .launcher
            .checks()
            .iter()
            .flat_map(|check| &check.problems)
            .filter(|problem| !problem.only_warning)
            .count();
        match missing {
            0 => "Ready".to_owned(),
            1 => "One thing left".to_owned(),
            n => format!("{n} things left"),
        }
    }

    /// The lake with the ring, what is left to do, and the Play button.
    fn hero(&self, ui: &mut Ui, area: Rect, window: Rect, actions: &mut Vec<Action>) {
        let pieces = self.pieces();
        let shown = pieces.clone().unwrap_or_else(|| vec![Piece::Unknown; 4]);
        let ready = shown.iter().filter(|piece| **piece == Piece::Ready).count();
        let playable = pieces.is_some()
            && shown
                .iter()
                .all(|piece| matches!(piece, Piece::Ready | Piece::Warning));
        let id = ui.scope_id();
        let mended = ui
            .ctx()
            .animate_bool_with_time(id.with("ring"), playable, 0.9);
        // Every part that is ready brings some light, the last one all of it.
        let target = if playable {
            1.0
        } else {
            0.4 * ready as f32 / shown.len() as f32
        };
        let brightness = ui
            .ctx()
            .animate_value_with_time(id.with("light"), target, 1.2);
        // egui does not count the very first frame of an animation as one.
        if (brightness - target).abs() > 0.001 {
            ui.ctx().request_repaint();
        }

        let center = pos2(area.center().x, area.top() + area.height() * 0.31);
        let radius = (area.height() * 0.17).min(area.width() * 0.2);
        self.scene.paint(ui.painter(), window, center, brightness);
        scene::paint_ring(ui.painter(), center, radius, &shown, mended);

        let word = Rect::from_center_size(center, vec2(radius * 1.7, 44.0));
        ui.place(
            word,
            Label::new(RichText::new(self.summary()).font(theme::display(32.0))),
        );
        let detail = if let Some(busy) = self.launcher.busy() {
            busy.to_owned()
        } else {
            match self.active_count() {
                0 => String::new(),
                1 => "1 mod".to_owned(),
                n => format!("{n} mods"),
            }
        };
        let below = word.translate(vec2(0.0, 32.0));
        ui.place(below, Label::new(RichText::new(detail).color(HAZE)));

        let mut top = center.y + radius + 40.0;
        if pieces.is_some() {
            self.legend(ui, pos2(area.center().x, top));
            top += 30.0;
        }

        let foot = Rect::from_min_max(pos2(area.left(), area.bottom() - 132.0), area.max);
        let width = (area.width() - 64.0).min(600.0);
        let middle = Rect::from_min_max(
            pos2(area.center().x - width / 2.0, top),
            pos2(area.center().x + width / 2.0, foot.top() - 8.0),
        );
        ui.scope_builder(UiBuilder::new().max_rect(middle), |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                if let Some(notice) = self.launcher.notice() {
                    self.notice(ui, notice, actions);
                }
                if self.launcher.storage_dir().is_none() {
                    Self::welcome(ui, actions);
                } else {
                    self.problems(ui, actions);
                }
            });
        });
        ui.scope_builder(UiBuilder::new().max_rect(foot), |ui| self.foot(ui, actions));
    }

    fn active_count(&self) -> usize {
        self.launcher
            .choices()
            .iter()
            .filter(|choice| self.launcher.is_active(&choice.id))
            .count()
    }

    /// Names the ring's pieces in one centred line.
    fn legend(&self, ui: &Ui, center: egui::Pos2) {
        const DOT: f32 = 16.0;
        const SPACE: f32 = 22.0;
        let painter = ui.painter();
        let names: Vec<_> = self
            .launcher
            .checks()
            .iter()
            .map(|check| {
                let piece = piece_of(check);
                let color = match piece {
                    Piece::Ready => MIST,
                    _ => piece.color(),
                };
                let font = egui::FontId::proportional(16.0);
                let text = painter.layout_no_wrap(part_name(check.part).to_owned(), font, color);
                (piece, text)
            })
            .collect();
        let total: f32 = names
            .iter()
            .map(|(_, text)| text.size().x + DOT)
            .sum::<f32>()
            + SPACE * names.len().saturating_sub(1) as f32;
        let mut x = center.x - total / 2.0;
        for (piece, text) in names {
            let dot = pos2(x + 4.0, center.y);
            if piece == Piece::Ready {
                painter.circle_filled(dot, 4.0, GOLD);
            } else {
                painter.circle_stroke(dot, 3.5, Stroke::new(1.5, piece.color()));
            }
            let size = text.size();
            painter.galley(pos2(x + DOT, center.y - size.y / 2.0), text, MIST);
            x += DOT + size.x + SPACE;
        }
    }

    fn foot(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.vertical_centered(|ui| {
            if self.launcher.storage_dir().is_some() {
                let text = if self.launcher.is_running() {
                    "Elden Ring is running"
                } else {
                    "Play"
                };
                if play_button(ui, text, self.launcher.can_play()).clicked() {
                    actions.push(Action::Play);
                }
            } else {
                ui.add_space(58.0);
            }
            ui.add_space(8.0);
            let links = [
                (
                    "Play without mods",
                    "Starts the normal game through Steam, with online play",
                    Action::PlayWithoutMods,
                ),
                (
                    "Open logs",
                    "Opens the folder with last-start.log and your save backups",
                    Action::OpenLogs,
                ),
                (
                    "Copy report",
                    "Copies versions, mods and logs, without your password",
                    Action::CopyReport,
                ),
            ];
            let gap = 30.0;
            let font = egui::FontId::proportional(17.0);
            let widths = links.iter().map(|(text, ..)| {
                let text = (*text).to_owned();
                ui.painter()
                    .layout_no_wrap(text, font.clone(), HAZE)
                    .size()
                    .x
            });
            let width = widths.sum::<f32>() + gap * (links.len() - 1) as f32;
            ui.allocate_ui(vec2(width, 34.0), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    ui.spacing_mut().button_padding.x = 0.0;
                    for (text, hint, action) in links {
                        let link = Button::new(RichText::new(text).color(HAZE)).frame(false);
                        if ui.add(link).on_hover_text(hint).clicked() {
                            actions.push(action);
                        }
                    }
                });
            });
        });
    }

    fn welcome(ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("Where are your mods?").font(theme::display(34.0)));
            ui.label(
                "Put your downloads from Nexus into one folder, as ZIP files or unpacked. The \
                 launcher reads them from there and leaves your game folder as it is.",
            );
            ui.add_space(12.0);
            let text = RichText::new("Choose folder")
                .font(theme::strong(20.0))
                .color(DEEP);
            let button = Button::new(text).fill(GOLD).min_size(vec2(210.0, 50.0));
            if ui.add(button).clicked() {
                actions.push(Action::ChooseStorage);
            }
        });
    }

    fn notice(&self, ui: &mut Ui, notice: &Notice, actions: &mut Vec<Action>) {
        let (text, color) = match notice {
            Notice::Good(text) => (text, GOLD),
            Notice::Bad(text) => (text, SCARLET),
            Notice::Closed(verdict) => (&verdict.text, SCARLET),
        };
        card(color).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(text);
            ui.horizontal(|ui| {
                if let Notice::Closed(verdict) = notice {
                    if let Some(fix) = &verdict.fix
                        && ui.button(fix_name(fix)).clicked()
                    {
                        actions.push(Action::Fix(fix.clone()));
                    }
                    if verdict.try_compatible
                        && ui
                            .add_enabled(
                                self.launcher.can_play(),
                                Button::new("Try compatibility mode"),
                            )
                            .on_hover_text("Starts again and leaves the game's memory alone")
                            .clicked()
                    {
                        actions.push(Action::PlayCompatible);
                    }
                    if ui.button("Copy the report").clicked() {
                        actions.push(Action::CopyReport);
                    }
                }
                if ui.button("Close").clicked() {
                    actions.push(Action::DismissNotice);
                }
            });
        });
        ui.add_space(4.0);
    }

    /// What stands between the player and the game.
    fn problems(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if self.launcher.busy() == Some("Reading your mods") {
            return;
        }
        let problems = self
            .launcher
            .checks()
            .iter()
            .flat_map(|check| &check.problems);
        for problem in problems {
            Self::problem(ui, problem, actions);
        }
    }

    fn problem(ui: &mut Ui, problem: &Problem, actions: &mut Vec<Action>) {
        let color = if problem.only_warning { GOLD } else { SCARLET };
        card(color).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let font = egui::FontId::proportional(17.0);
            let height = ui.spacing().interact_size.y;
            let button = problem.fix.as_ref().map(|fix| {
                let text = fix_name(fix).to_owned();
                let text = ui.painter().layout_no_wrap(text, font.clone(), MIST);
                let width = text.size().x + 2.0 * ui.spacing().button_padding.x;
                (fix, vec2(width, height))
            });
            let reserved = button.as_ref().map_or(0.0, |(_, size)| size.x + 20.0);
            let width = ui.available_width() - reserved;
            let text = ui
                .painter()
                .layout(problem.text.clone(), font.clone(), MIST, width);
            let size = vec2(ui.available_width(), text.size().y.max(height));
            let (row, _) = ui.allocate_exact_size(size, Sense::hover());
            let left = Rect::from_min_size(row.min, vec2(width, row.height()));
            let label = Rect::from_center_size(left.center(), vec2(width, text.size().y));
            ui.scope_builder(UiBuilder::new().max_rect(label), |ui| {
                ui.add(Label::new(&problem.text).wrap());
            });
            if let Some((fix, size)) = button {
                let place = Align2::RIGHT_CENTER.align_size_within_rect(size, row);
                if ui.put(place, Button::new(fix_name(fix))).clicked() {
                    actions.push(Action::Fix(fix.clone()));
                }
            }
        });
    }

    fn panel(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 26.0;
            for (tab, name) in [
                (Tab::Together, "Together"),
                (Tab::Mods, "Mods"),
                (Tab::Settings, "Settings"),
            ] {
                if tab_button(ui, name, self.tab == tab).clicked() {
                    self.tab = tab;
                }
            }
        });
        let line = ui.min_rect().bottom() + 2.0;
        let across = ui.max_rect().x_range();
        ui.painter().hline(across, line, Stroke::new(1.0, LINE));
        ui.add_space(16.0);
        ScrollArea::vertical()
            .id_salt(self.tab as u8)
            .auto_shrink(false)
            .show(ui, |ui| match self.tab {
                Tab::Together => self.together(ui, actions),
                Tab::Mods => self.mods(ui, actions),
                Tab::Settings => self.settings(ui, actions),
            });
    }

    fn together(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if let Some(key) = self.launcher.session_key() {
            ui.heading("You are in a friend's session");
            ui.label("Their key decides these mods and all co-op settings. The rest stays yours.");
            ui.add_space(6.0);
            for shared in &key.mods {
                bullet(ui, &shared.name);
            }
            ui.add_space(10.0);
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
        ui.heading("Join a friend");
        ui.label("Paste their key, and your setup will match theirs.");
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let input = TextEdit::singleline(&mut self.key_input)
                .hint_text("Session key")
                .desired_width((ui.available_width() - 90.0).max(120.0))
                .margin(Margin::symmetric(12, 8));
            let entered =
                ui.add(input).lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let has_text = !self.key_input.trim().is_empty();
            let clicked = ui.add_enabled(has_text, Button::new("Use key")).clicked();
            if has_text && (clicked || entered) {
                actions.push(Action::UseKey);
            }
        });

        ui.add_space(30.0);
        ui.heading("Invite friends");
        ui.label("One key sets up your friends like this:");
        ui.add_space(4.0);
        for choice in self.launcher.choices() {
            if choice.scope == Scope::Everyone
                && self.launcher.is_active(&choice.id)
                && let Some(found) = self.launcher.find_mod(&choice.id)
            {
                bullet(ui, &found.name);
            }
        }
        bullet(ui, "Your co-op settings and password");
        ui.add_space(10.0);
        let text = RichText::new("Create key").font(theme::strong(18.0));
        let button = Button::new(text)
            .stroke(Stroke::new(1.0, GOLD))
            .min_size(vec2(170.0, 44.0));
        if ui.horizontal(|ui| ui.add(button)).inner.clicked() {
            actions.push(Action::CreateKey);
        }
    }

    fn mods(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let storage = self.launcher.storage();
        ui.horizontal(|ui| {
            if let Some(dir) = self.launcher.storage_dir()
                && ui
                    .button("Open folder")
                    .on_hover_text(dir.display().to_string())
                    .clicked()
            {
                actions.push(Action::OpenFolder(dir.to_path_buf()));
            }
            if ui.button("Change folder").clicked() {
                actions.push(Action::ChooseStorage);
            }
            if ui.button("Look again").clicked() {
                actions.push(Action::Rescan);
            }
        });
        ui.add_space(8.0);
        if !storage.archives.is_empty() {
            card(GOLD).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(match storage.archives.len() {
                        1 => "1 ZIP file is not unpacked yet".to_owned(),
                        n => format!("{n} ZIP files are not unpacked yet"),
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let idle = self.launcher.busy().is_none();
                        if ui.add_enabled(idle, Button::new("Unpack")).clicked() {
                            actions.push(Action::Unpack);
                        }
                    });
                });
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
        ui.add_space(4.0);
        if count > 1 {
            hint(
                ui,
                "When two mods change the same file, the lower one wins.",
            );
        }
        if !storage.ignored.is_empty() {
            hint(
                ui,
                &format!("No mod found in: {}", storage.ignored.join(", ")),
            );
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
                let enabled = self.launcher.is_active(&choice.id);
                let toggled = ui
                    .add_enabled_ui(!decided_by_key, |ui| switch(ui, enabled, &found.name))
                    .inner
                    .on_hover_text(&choice.id)
                    .on_disabled_hover_text("The session key decides this one");
                if toggled.clicked() {
                    actions.push(Action::Enable(choice.id.clone(), !enabled));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let last = index + 1 == count;
                    if arrow_button(ui, !following && !last, false).clicked() {
                        actions.push(Action::Move(index, false));
                    }
                    if arrow_button(ui, !following && index > 0, true).clicked() {
                        actions.push(Action::Move(index, true));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let color = if enabled { MIST } else { HAZE };
                        ui.add(Label::new(RichText::new(&found.name).color(color)).truncate());
                    });
                });
            });
            let text = match found.kind {
                ModKind::SeamlessCoop => return,
                ModKind::Randomizer => "Open randomizer",
                ModKind::Other if choice.scope == Scope::Everyone => "Everyone needs it",
                ModKind::Other => "Only for me",
            };
            ui.horizontal(|ui| {
                ui.add_space(SWITCH.x + ui.spacing().item_spacing.x);
                if found.kind == ModKind::Randomizer {
                    if ui.button(text).clicked() {
                        actions.push(Action::Fix(Fix::OpenRandomizer));
                    }
                    return;
                }
                let help = "Click to change. Mods that only change looks or sounds can stay \
                            yours alone. All others must be the same for everyone.";
                let button = ui.add_enabled(!following, Button::new(text));
                if button.on_hover_text(help).clicked() {
                    let other = match choice.scope {
                        Scope::Everyone => Scope::OnlyMe,
                        Scope::OnlyMe => Scope::Everyone,
                    };
                    actions.push(Action::SetScope(choice.id.clone(), other));
                }
            });
        };
        Frame::new()
            .fill(RAISED)
            .stroke(Stroke::new(1.0, LINE))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(14, 10))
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
        ui.heading("Co-op");
        ui.label(if rows.is_empty() {
            "Turn on Seamless Co-op to change its settings here."
        } else if following {
            "These come from the session key."
        } else {
            "The host's values count for everyone in the session."
        });
        ui.add_space(4.0);
        for row in rows {
            ui.horizontal(|ui| {
                let label = ui
                    .label(setting_name(&row.setting))
                    .on_hover_text(&row.help);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_enabled_ui(!following, |ui| {
                        if let Some(value) = self.setting_input(ui, &row, &label) {
                            actions.push(Action::Change(Setting {
                                value,
                                ..row.setting.clone()
                            }));
                        }
                    });
                });
            });
            let across = ui.max_rect().x_range();
            let line = ui.min_rect().bottom() + 3.0;
            ui.painter().hline(across, line, Stroke::new(1.0, LINE));
        }

        ui.add_space(30.0);
        ui.heading("Start");
        if self.launcher.uses_own_start() {
            hint(
                ui,
                "Seamless Co-op is the only mod that is on, so its own ersc_launcher.exe starts \
                 the game. For that, the launcher copies it and the SeamlessCoop folder into the \
                 game folder. With more mods, me3 starts the game.",
            );
            return;
        }
        let possible = self.launcher.can_be_compatible();
        ui.horizontal(|ui| {
            ui.label("Compatibility mode");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let on = self.launcher.is_compatible();
                let toggled = ui
                    .add_enabled_ui(possible, |ui| switch(ui, on, "Compatibility mode"))
                    .inner
                    .on_disabled_hover_text("Needs me3 0.10 or newer");
                if toggled.clicked() {
                    actions.push(Action::SetCompatible(!on));
                }
            });
        });
        hint(
            ui,
            "For a game that crashes while starting. me3 then leaves the game's memory limits \
             as they are, so very large mods can run out of memory.",
        );
    }

    /// Draws the input for one setting. Returns a new value to save.
    fn setting_input(&mut self, ui: &mut Ui, row: &SettingRow, label: &Response) -> Option<String> {
        let current = &row.setting.value;
        let help = row.help.to_ascii_lowercase();
        let is_switch = help.contains("0=false") || help.contains("0 = false");
        if is_switch && (current == "0" || current == "1") {
            let on = current == "1";
            let response = switch(ui, on, &setting_name(&row.setting));
            return response
                .clicked()
                .then(|| if on { "0" } else { "1" }.to_owned());
        }
        if row.setting.is_password() {
            return ui
                .horizontal(|ui| {
                    let text = if self.show_password { "Hide" } else { "Show" };
                    if ui.button(text).clicked() {
                        self.show_password = !self.show_password;
                    }
                    self.text_input(ui, row, label, !self.show_password)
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
            .desired_width(190.0)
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
        if let Some(report) = self.launcher.take_report() {
            ctx.copy_text(report);
        }

        let mut actions = Vec::new();
        let frame = Frame::new().fill(DEEP).inner_margin(Margin::ZERO);
        CentralPanel::default().frame(frame).show(ui, |ui| {
            let window = ui.max_rect();
            let has_panel = self.launcher.storage_dir().is_some();
            let split = window.right() - if has_panel { PANEL_WIDTH } else { 0.0 };
            let (hero, panel) = window.split_left_right_at_x(split);
            self.hero(ui, hero, window, &mut actions);
            if has_panel {
                ui.painter().rect_filled(panel, 0.0, GLASS);
                ui.painter()
                    .vline(split, panel.y_range(), Stroke::new(1.0, LINE));
                let inside = UiBuilder::new().max_rect(panel.shrink2(vec2(26.0, 20.0)));
                ui.scope_builder(inside, |ui| self.panel(ui, &mut actions));
            }
        });
        for action in actions {
            self.handle(&ctx, action);
            ctx.request_repaint();
        }
    }
}

fn card(color: Color32) -> Frame {
    Frame::new()
        .fill(GLASS)
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.7)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(16, 12))
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).small().color(HAZE));
}

fn bullet(ui: &mut Ui, text: &str) {
    ui.scope(|ui| {
        ui.spacing_mut().interact_size.y = 22.0;
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().circle_filled(dot.center(), 3.0, GOLD);
            ui.label(text);
        });
    });
}

fn tab_button(ui: &mut Ui, name: &str, selected: bool) -> Response {
    let color = if selected { MIST } else { HAZE };
    let text = RichText::new(name).font(theme::display(23.0)).color(color);
    let response = ui.add(Button::new(text).frame(false).min_size(vec2(0.0, 40.0)));
    if selected {
        let rect = response.rect;
        let line = Stroke::new(2.0, GOLD);
        ui.painter()
            .hline(rect.x_range(), rect.bottom() + 5.0, line);
    }
    response
}

fn play_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(320.0, 58.0), sense);
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, enabled, text));
    let radius = CornerRadius::same(8);
    let painter = ui.painter();
    let color = if enabled {
        let lift = ui
            .ctx()
            .animate_bool(response.id, response.hovered() || response.has_focus());
        for step in 1_u8..7 {
            let grow = f32::from(step) * (3.0 + 2.0 * lift);
            let halo = GOLD.gamma_multiply(0.035 + 0.02 * lift);
            painter.rect_filled(rect.expand(grow), 8.0 + grow, halo);
        }
        let fill = if response.is_pointer_button_down_on() {
            GOLD.gamma_multiply(0.85)
        } else {
            GOLD
        };
        painter.rect_filled(rect, radius, fill);
        let edge = Stroke::new(1.0, Color32::from_rgb(0xFF, 0xEC, 0xC0));
        painter.rect_stroke(rect, radius, edge, StrokeKind::Inside);
        DEEP
    } else {
        painter.rect_filled(rect, radius, GLASS);
        painter.rect_stroke(rect, radius, Stroke::new(1.0, LINE), StrokeKind::Inside);
        HAZE
    };
    let font = theme::strong(23.0);
    painter.text(rect.center(), Align2::CENTER_CENTER, text, font, color);
    if enabled {
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        response
    }
}

const SWITCH: Vec2 = Vec2::new(40.0, 22.0);

/// An on/off switch. Reports clicks and leaves the value to the caller.
fn switch(ui: &mut Ui, on: bool, name: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(SWITCH, Sense::click());
    response.widget_info(|| WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), on, name));
    let share = ui.ctx().animate_bool(response.id, on);
    let half = rect.height() / 2.0;
    let track = CONTROL.lerp_to_gamma(GOLD, share);
    let edge = if response.has_focus() || response.hovered() {
        MIST
    } else {
        LINE
    };
    let painter = ui.painter();
    painter.rect_filled(rect, half, track);
    painter.rect_stroke(rect, half, Stroke::new(1.0, edge), StrokeKind::Outside);
    let x = egui::lerp((rect.left() + half)..=(rect.right() - half), share);
    let knob = HAZE.lerp_to_gamma(DEEP, share);
    painter.circle_filled(pos2(x, rect.center().y), half - 4.0, knob);
    response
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
        Part::Loader => "me3",
        Part::Mods => "Mods",
        Part::Settings => "Co-op",
        Part::Randomizer => "Randomizer",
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
