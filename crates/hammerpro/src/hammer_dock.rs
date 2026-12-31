//! CSEET: the right side of Hammer++ (`layout.hammer_dock`): Select, Current texture, VisGroups and Objects, and in
//! Advanced the buttons of the other panels, which open as windows. Everything here uses the state and the functions
//! of the normal panels; the normal dock and its width come back unchanged when it is switched off.

use egui::{Align, Color32, ComboBox, Layout, RichText, Stroke, Ui, UiBuilder, pos2, vec2};
use hp_app::layout::{LayoutLevel, dock_key_of};
use hp_app::state::RightTab;
use hp_app::{Action, ToolId, t};
use hp_ui_shell::common::{action_enabled, with_action_tooltip};
use hp_ui_shell::icons::{self, Icon};

use crate::app::{HammerProApp, panel_key, tool_index, tool_panel};
use crate::panel_layout as pl;

const WIDTH_MIN: f32 = 176.0;
const GAP: f32 = 4.0;
const VISGROUPS_MIN: f32 = 170.0;
const PICTURE: f32 = 80.0;
/// The tab the state rests on; any other one asks for its panel.
const REST: RightTab = RightTab::Visgroups;

#[derive(Default)]
pub(crate) struct HammerDock {
    shown: bool,
    tool_window: bool,
    /// Folder of prefabs chosen under Categories. None: entities or primitives, as the tool wants.
    category: Option<(usize, String)>,
    category_tool: Option<ToolId>,
    /// Height of the parts below VisGroups in the last frame.
    below: f32,
    pub(crate) tab_before_popup: RightTab,
}

impl HammerDock {
    /// The normal dock is shown.
    pub(crate) fn leave(&mut self) {
        self.shown = false;
    }
}

/// A panel that opens as a window: its tab and the text key of its name.
type Panel = (RightTab, &'static str);

const MAIN_PANELS: [Panel; 6] = [
    (RightTab::Entity, "dock.entity"),
    (RightTab::Models, "dock.models"),
    (RightTab::Package(hp_ui_entities::PARTICLE_TAB), "hdock.particle"),
    (RightTab::Package("lighting"), "hdock.lighting"),
    (RightTab::Package(crate::dispatch::PREFABS_TAB), "prefabs.tab"),
    (RightTab::Package("history"), "workflow.history"),
];

const OTHER_PANELS: [Panel; 8] = [
    (RightTab::Textures, "dock.textures"),
    (RightTab::Visgroups, "dock.visgroups"),
    (RightTab::Outliner, "dock.outliner"),
    (RightTab::Package("map_assets"), "action.show_map_assets"),
    (RightTab::Package("instance"), "instances.tab"),
    (RightTab::Package("budget"), "action.show_budget"),
    (RightTab::Package(hp_ui_entities::SOUND_TAB), "entities.dock_sounds"),
    (RightTab::Package("cinematic"), "action.show_cinematic"),
];

/// How many steps a window opens from the first place, so that two panels never cover each other fully.
pub(crate) fn panel_step(tab: RightTab) -> usize {
    MAIN_PANELS.iter().chain(&OTHER_PANELS).position(|(t, _)| *t == tab).unwrap_or(0)
}

fn boxed<R>(ui: &mut Ui, title: Option<&str>, add: impl FnOnce(&mut Ui) -> R) -> R {
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    let r = egui::Frame::NONE.stroke(line).inner_margin(egui::Margin::symmetric(6, 5)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        if let Some(title) = title {
            ui.label(title);
        }
        add(ui)
    });
    ui.add_space(GAP);
    r.inner
}

fn wide_button(ui: &mut Ui, text: &str, on: bool) -> egui::Response {
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    ui.add_sized(size, egui::Button::new(text).selected(on).truncate())
}

/// Colour of the names of what is new in CSEET.
fn new_ink() -> Color32 {
    if hp_app::theme::is_dark() { Color32::from_rgb(0x5f, 0xd3, 0xf3) } else { Color32::from_rgb(0, 0x61, 0x7f) }
}

/// Icons of panels that have none among the tools, drawn on a 24 x 24 field.
fn panel_icon(ui: &Ui, tab: RightTab, center: egui::Pos2) {
    let color = ui.visuals().text_color();
    let p = ui.painter();
    let icon = match tab {
        RightTab::Entity => Some(Icon::Tool(ToolId::Entity)),
        RightTab::Models => Some(Icon::Tool(ToolId::Block)),
        RightTab::Package(id) if id == crate::dispatch::PREFABS_TAB => Some(Icon::Group),
        _ => None,
    };
    if let Some(icon) = icon {
        icons::paint(p, center, color, icon, 0.85);
        return;
    }
    let k = 20.0 / 24.0;
    let at = |x: f32, y: f32| pos2(center.x + (x - 12.0) * k, center.y + (y - 12.0) * k);
    let stroke = Stroke::new(1.4, color);
    let line = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([at(a.0, a.1), at(b.0, b.1)], stroke);
    };
    match tab {
        RightTab::Package("lighting") => {
            p.circle_stroke(center, 3.6 * k, stroke);
            for i in 0..8 {
                let (sin, cos) = (std::f32::consts::FRAC_PI_4 * i as f32).sin_cos();
                line((12.0 + 6.5 * cos, 12.0 + 6.5 * sin), (12.0 + 9.0 * cos, 12.0 + 9.0 * sin));
            }
        }
        RightTab::Package("history") => {
            let rect = egui::Rect::from_two_pos(at(3.0, 5.0), at(21.0, 19.0));
            p.rect_stroke(rect, 1.0, stroke, egui::StrokeKind::Middle);
            line((3.0, 10.0), (21.0, 10.0));
            line((9.0, 5.0), (9.0, 10.0));
            line((7.0, 13.0), (13.0, 13.0));
            line((10.0, 16.0), (18.0, 16.0));
        }
        _ => {
            for (x, y, r) in [(9.0, 10.0, 5.5), (17.5, 6.5, 3.0), (17.0, 17.0, 3.5)] {
                line((x - r, y), (x + r, y));
                line((x, y - r), (x, y + r));
            }
        }
    }
}

impl HammerProApp {
    fn dock_window_open(&self, tab: RightTab) -> bool {
        let layout = &self.state.settings.layout;
        if tab == RightTab::Entity && layout.use_properties_popup() {
            return self.state.ui.show_properties;
        }
        layout.dock_windows.contains(&panel_key(tab))
    }

    /// Opens a panel as a window next to the Hammer++ right side.
    pub(crate) fn open_dock_window(&mut self, tab: RightTab) {
        if tab == RightTab::Tool {
            self.hammer_dock.tool_window = true;
            return;
        }
        let s = &mut self.state.settings;
        match tab {
            RightTab::Textures => s.ui.show_texture_browser = true,
            RightTab::Entity => s.ui.show_entity_properties = true,
            RightTab::Models => s.ui.show_model_browser = true,
            RightTab::Visgroups => s.ui.show_visgroups = true,
            RightTab::Outliner => s.ui.show_outliner = true,
            RightTab::Package("prefabs") => s.placement.show_prefabs = true,
            RightTab::Package("history") => s.workflow.show_history = true,
            RightTab::Package("map_assets") => s.content.show_map_assets = true,
            RightTab::Package("budget") => s.budget.show_panel = true,
            RightTab::Package("cinematic") => self.state.runtime.cine.show_panel = true,
            RightTab::Package("sounds") => {
                s.browser.show_sound_browser = true;
                self.state.runtime.entities.sound_window = false;
            }
            RightTab::Package("particles") => {
                s.browser.show_particle_browser = true;
                self.state.runtime.entities.particle_window = false;
            }
            RightTab::Package(_) | RightTab::Tool => {}
        }
        self.state.settings.layout.dock_windows.insert(panel_key(tab));
        self.state.settings_dirty = true;
    }

    fn flip_dock_window(&mut self, tab: RightTab) {
        if !self.dock_window_open(tab) {
            self.show_panel(tab);
        } else if tab == RightTab::Entity && self.state.settings.layout.use_properties_popup() {
            self.state.ui.show_properties = false;
        } else {
            self.state.settings.layout.dock_windows.remove(&panel_key(tab));
            self.state.settings_dirty = true;
        }
    }

    /// The actions that show a panel open and close its window here.
    pub(crate) fn toggle_dock_window(&mut self, action: Action) -> bool {
        if !self.state.settings.layout.hammer_dock {
            return false;
        }
        let Some(key) = dock_key_of(action) else { return false };
        let Some((tab, _)) = MAIN_PANELS.iter().chain(&OTHER_PANELS).find(|(tab, _)| panel_key(*tab) == key) else {
            return false;
        };
        self.flip_dock_window(*tab);
        self.state.ui.focus_texture_search |= action == Action::ShowTextureBrowser;
        true
    }

    pub(crate) fn hammer_tool_switched(&mut self, tool: usize) {
        self.hammer_dock.tool_window = self.tools[tool].wants_side_panel();
        if self.state.ui.right_tab == RightTab::Tool {
            self.state.ui.right_tab = REST;
        }
    }

    /// The options row of a tool whose options are in a window.
    pub(crate) fn tool_window_hint(&mut self, ui: &mut Ui) {
        let button = egui::Button::new(t!("hdock.tool_options")).selected(self.hammer_dock.tool_window);
        if ui.add(button).on_hover_text(t!("hdock.tool_options_tip")).clicked() {
            self.hammer_dock.tool_window = !self.hammer_dock.tool_window;
        }
    }

    /// Panels asked for by other parts of the editor through `right_tab` open as windows.
    fn take_panel_request(&mut self) {
        let first = !std::mem::replace(&mut self.hammer_dock.shown, true);
        let tab = std::mem::replace(&mut self.state.ui.right_tab, REST);
        if tab == RightTab::Tool || (!first && tab != REST) {
            self.open_dock_window(tab);
        }
        self.hammer_dock.tab_before_popup = REST;
    }

    pub(crate) fn hammer_dock(&mut self, ui: &mut Ui) {
        self.take_panel_request();
        let tabs = self.dock_tabs();
        let known: Vec<String> = tabs.iter().map(|(tab, _)| panel_key(*tab)).collect();
        // A panel switched off elsewhere closes its window.
        self.state.settings.layout.dock_windows.retain(|k| known.contains(k));
        let ctx = ui.ctx().clone();
        self.floating_panels(&ctx, &tabs);

        let max = pl::dock_max(ui.available_width());
        let wanted = f32::from(self.state.settings.layout.hammer_dock_width);
        let frame = egui::Frame::side_top_panel(ui.style()).inner_margin(egui::Margin::same(4));
        let range = (WIDTH_MIN, max);
        let r = pl::sized_panel_in(ui, pl::Side::Right, "hp_hammer_dock", wanted, range, Some(frame), |ui| {
            for style in [egui::TextStyle::Body, egui::TextStyle::Button] {
                if let Some(font) = ui.style_mut().text_styles.get_mut(&style) {
                    font.size = 12.0;
                }
            }
            let s = ui.spacing_mut();
            s.interact_size.y = 20.0;
            s.button_padding = vec2(5.0, 1.0);
            s.item_spacing = vec2(4.0, 3.0);
            self.hammer_parts(ui);
        });
        self.state.ui.dock_size = r.size;
        if let Some(width) = r.committed {
            self.state.settings.layout.hammer_dock_width = width.clamp(WIDTH_MIN, 2000.0) as u16;
            self.state.settings_dirty = true;
        }
        self.tool_window(&ctx, r.size);
    }

    /// The options of a tool that needs more room than the options row.
    fn tool_window(&mut self, ctx: &egui::Context, dock: f32) {
        let i = tool_index(self.state.tool);
        if !self.hammer_dock.tool_window || !self.tools[i].wants_side_panel() {
            return;
        }
        let screen = ctx.content_rect();
        let size = vec2(300.0, (screen.height() * 0.6).clamp(260.0, 620.0));
        let mut open = true;
        hp_app::chrome::Window::new(t!(self.tools[i].panel_label_key()))
            .id(egui::Id::unique("hp_tool_window"))
            .open(&mut open)
            .default_pos(pos2(screen.right() - dock - size.x - 40.0, screen.top() + 130.0))
            .default_size(size)
            .min_width(240.0)
            .resizable(true)
            .show(ctx, |ui| {
                tool_panel(ui, self.tools[i].as_mut(), &mut self.state);
            });
        self.hammer_dock.tool_window = open;
    }

    fn hammer_parts(&mut self, ui: &mut Ui) {
        let height = ui.available_height();
        egui::ScrollArea::vertical().id_salt("hp_hammer_dock_scroll").auto_shrink([false, false]).show(ui, |ui| {
            let spacing = std::mem::replace(&mut ui.spacing_mut().item_spacing.y, 0.0);
            let top = ui.cursor().top();
            let part = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)| {
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = spacing;
                    add(ui);
                });
            };
            part(ui, &mut |ui| self.select_part(ui));
            part(ui, &mut |ui| self.texture_part(ui));
            let free = height - (ui.cursor().top() - top) - self.hammer_dock.below - 1.0;
            part(ui, &mut |ui| self.visgroups_part(ui, free.max(VISGROUPS_MIN)));
            let start = ui.cursor().top();
            part(ui, &mut |ui| self.objects_part(ui));
            if self.advanced() {
                part(ui, &mut |ui| self.more_part(ui));
            }
            let below = ui.cursor().top() - start;
            if (below - self.hammer_dock.below).abs() > 0.5 {
                self.hammer_dock.below = below;
                ui.ctx().request_repaint();
            }
        });
    }

    fn advanced(&self) -> bool {
        self.state.settings.layout.level() == LayoutLevel::Advanced
    }

    fn select_part(&mut self, ui: &mut Ui) {
        boxed(ui, None, |ui| {
            ui.horizontal(|ui| {
                ui.label(t!("hdock.select"));
                if !self.advanced() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.panels_menu(ui));
                }
            });
            hp_ui_shell::toolbar::select_mode_column(ui, &mut self.state);
            let i = tool_index(self.state.tool);
            if self.tools[i].wants_side_panel() {
                let on = self.hammer_dock.tool_window;
                let button = wide_button(ui, t!("hdock.tool_options"), on);
                if button.on_hover_text(t!("hdock.tool_options_tip")).clicked() {
                    self.hammer_dock.tool_window = !on;
                }
            }
        });
    }

    fn texture_part(&mut self, ui: &mut Ui) {
        boxed(ui, Some(t!("hdock.texture")), |ui| {
            let state = &mut self.state;
            let name = state.current_material.clone();
            let shown = if name.is_empty() { t!("hdock.no_texture").to_owned() } else { name.clone() };
            let mut picked = None;
            let combo = ComboBox::from_id_salt("hp_hammer_texture")
                .width(ui.available_width())
                .selected_text(shown)
                .truncate()
                .show_ui(ui, |ui| {
                    for m in &state.settings.browser.recent_materials {
                        if ui.selectable_label(m.eq_ignore_ascii_case(&name), m).clicked() {
                            picked = Some(m.clone());
                        }
                    }
                });
            combo.response.on_hover_text(&name);
            if let Some(m) = picked {
                state.use_material(&m);
            }
            let thumb = hp_app::widgets::current_texture_thumb(&ui.ctx().clone(), state);
            ui.horizontal_top(|ui| {
                let (rect, picture) = ui.allocate_exact_size(vec2(PICTURE, PICTURE), egui::Sense::click());
                let (fill, line) = (ui.visuals().extreme_bg_color, ui.visuals().widgets.noninteractive.bg_stroke);
                ui.painter().rect(rect, 0.0, fill, line, egui::StrokeKind::Inside);
                if let Some(thumb) = &thumb {
                    thumb.paint(ui.painter(), rect.shrink(1.0), true);
                }
                if picture.on_hover_text(Action::BrowseTextures.label()).clicked() {
                    state.request(Action::BrowseTextures);
                }
                ui.vertical(|ui| {
                    let size = state.assets.material_info(&name).filter(|i| i.width > 0 && i.height > 0);
                    ui.label(size.map_or(String::new(), |i| format!("{}×{}", i.width, i.height)));
                    let browse = wide_button(ui, t!("hdock.browse"), false);
                    if with_action_tooltip(browse, state, Action::BrowseTextures).clicked() {
                        state.request(Action::BrowseTextures);
                    }
                    let replace = wide_button(ui, t!("hdock.replace"), false);
                    if replace.on_hover_text(t!("hdock.replace_tip")).clicked() {
                        let prefill = hp_ui_textures::shared::ReplacePrefill { find: name.clone(), replace: String::new() };
                        hp_ui_textures::shared::post_replace(ui.ctx(), prefill);
                        state.ui.show_replace_textures = true;
                    }
                });
            });
        });
    }

    fn visgroups_part(&mut self, ui: &mut Ui, height: f32) {
        let edit = boxed(ui, Some(t!("hdock.visgroups")), |ui| {
            // Title, frame and the gap under the box.
            let chrome = 10.0 + GAP + 15.0 + ui.spacing().item_spacing.y;
            let size = vec2(ui.available_width(), (height - chrome).floor());
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let area = UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min));
            self.visgroups.dock_ui(&mut ui.new_child(area), &mut self.state)
        });
        if edit {
            self.show_panel(RightTab::Visgroups);
        }
    }

    fn objects_part(&mut self, ui: &mut Ui) {
        let tool = self.state.tool;
        if self.hammer_dock.category_tool.replace(tool) != Some(tool) && tool == ToolId::Block {
            self.hammer_dock.category = None;
        }
        self.pkg.placement.prefabs.poll(ui.ctx(), &mut self.state);
        boxed(ui, None, |ui| {
            ui.horizontal(|ui| {
                ui.label(t!("hdock.move"));
                let w = ((ui.available_width() - ui.spacing().item_spacing.x) / 2.0).max(30.0);
                for (action, text) in
                    [(Action::MoveToWorld, t!("hdock.to_world")), (Action::TieToEntity, t!("hdock.to_entity"))]
                {
                    let on = action_enabled(&self.state, action);
                    let size = vec2(w, ui.spacing().interact_size.y);
                    let b = egui::Button::new(text).truncate().min_size(size);
                    let r = ui.add_enabled_ui(on, |ui| ui.add_sized(size, b)).inner;
                    if with_action_tooltip(r, &self.state, action).clicked() {
                        self.state.request(action);
                    }
                }
            });
            self.categories(ui);
            ui.label(t!("hdock.objects"));
            match self.hammer_dock.category.clone() {
                Some(folder) => self.prefab_combo(ui, &folder),
                None if tool == ToolId::Block => self.primitive_combo(ui),
                None => self.class_combo(ui),
            }
            if self.hammer_dock.category.is_none() {
                self.random_yaw(ui);
            }
            ui.add_space(2.0);
            let on = action_enabled(&self.state, Action::CreatePrefab);
            let r = ui.add_enabled_ui(on, |ui| wide_button(ui, t!("hdock.create_prefab"), false)).inner;
            if with_action_tooltip(r, &self.state, Action::CreatePrefab).clicked() {
                self.state.request(Action::CreatePrefab);
            }
        });
    }

    fn categories(&mut self, ui: &mut Ui) {
        ui.label(t!("hdock.categories"));
        let own = if self.state.tool == ToolId::Block { t!("hdock.primitives") } else { t!("hdock.entities") };
        let folders = self.pkg.placement.prefabs.categories();
        if self.hammer_dock.category.as_ref().is_some_and(|c| !folders.iter().any(|(f, _)| f == c)) {
            self.hammer_dock.category = None;
        }
        let before = self.hammer_dock.category.clone();
        let label = before.as_ref().and_then(|c| folders.iter().find(|(f, _)| f == c)).map_or(own, |(_, l)| l);
        ComboBox::from_id_salt("hp_hammer_category")
            .width(ui.available_width())
            .selected_text(label)
            .truncate()
            .show_ui(ui, |ui| {
                let category = &mut self.hammer_dock.category;
                ui.selectable_value(category, None, own);
                for (folder, label) in &folders {
                    ui.selectable_value(category, Some(folder.clone()), label);
                }
            });
        if self.hammer_dock.category.is_none() && before.is_some() {
            self.state.runtime.placement.armed_prefab = None;
        }
    }

    fn prefab_combo(&mut self, ui: &mut Ui, folder: &(usize, String)) {
        let list = self.pkg.placement.prefabs.in_category(folder);
        let armed = self.state.runtime.placement.armed_prefab.clone();
        let current = list.iter().find(|(_, p)| Some(p) == armed.as_ref());
        let mut picked = None;
        ComboBox::from_id_salt("hp_hammer_prefab")
            .width(ui.available_width())
            .selected_text(current.map_or(t!("hdock.pick_prefab"), |(n, _)| n))
            .truncate()
            .show_ui(ui, |ui| {
                for (name, path) in &list {
                    if ui.selectable_label(Some(path) == armed.as_ref(), name).clicked() {
                        picked = Some(path.clone());
                    }
                }
            });
        if let Some(path) = picked {
            hp_ui_mapping::prefabs::arm(ui.ctx(), &mut self.state, &path);
        }
    }

    fn option(&self, tool: ToolId, key: &str) -> Option<String> {
        self.tools[tool_index(tool)].option_values().into_iter().find(|o| o.key == key).map(|o| o.value)
    }

    fn primitive_combo(&mut self, ui: &mut Ui) {
        let kinds = hp_geom::Primitive::ALL;
        let current = self.option(ToolId::Block, "kind");
        let now = kinds.into_iter().find(|k| current.as_deref() == Some(format!("{k:?}").to_ascii_lowercase().as_str()));
        let name = |k: hp_geom::Primitive| t!(hp_tools_create::primitive_key(k));
        let mut picked = None;
        ComboBox::from_id_salt("hp_hammer_primitive")
            .width(ui.available_width())
            .height(320.0)
            .selected_text(now.map_or("", name))
            .truncate()
            .show_ui(ui, |ui| {
                for k in kinds {
                    if ui.selectable_label(now == Some(k), name(k)).clicked() {
                        picked = Some(k);
                    }
                }
            });
        if let Some(k) = picked {
            self.tools[tool_index(ToolId::Block)].set_option(&mut self.state, "kind", &format!("{k:?}"));
        }
    }

    fn class_combo(&mut self, ui: &mut Ui) {
        let class = match self.state.current_entity_class.trim() {
            "" => self.state.settings.edit.default_point_entity.clone(),
            c => c.to_owned(),
        };
        if let Some(class) = hp_ui_entities::point_class_combo(ui, &self.state, &class) {
            self.state.runtime.placement.armed_prefab = None;
            self.tools[tool_index(ToolId::Entity)].set_option(&mut self.state, "class", &class);
        }
    }

    /// For the tools that can turn what they place.
    fn random_yaw(&mut self, ui: &mut Ui) {
        let tool = self.state.tool;
        let Some(value) = self.option(tool, "random_yaw") else { return };
        let mut on = value == "on";
        let check = ui.checkbox(&mut on, t!("hdock.random_yaw")).on_hover_text(t!("hdock.random_yaw_tip"));
        if check.changed() {
            let value = if on { "on" } else { "off" };
            self.tools[tool_index(tool)].set_option(&mut self.state, "random_yaw", value);
        }
    }

    fn more_part(&mut self, ui: &mut Ui) {
        boxed(ui, None, |ui| {
            ui.horizontal(|ui| {
                ui.label(t!("hdock.more"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| self.panels_menu(ui));
            });
            let names = self.state.settings.layout.shown_name_size();
            let size = vec2((ui.available_width() / 3.0).floor(), 25.0 + names.map_or(0.0, |s| s * 1.25));
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            for row in MAIN_PANELS.chunks(3) {
                ui.horizontal(|ui| {
                    for (tab, key) in row {
                        if self.panel_tile(ui, *tab, t!(*key), size, names) {
                            self.flip_dock_window(*tab);
                        }
                    }
                });
            }
        });
    }

    fn panel_tile(&self, ui: &mut Ui, tab: RightTab, name: &str, size: egui::Vec2, names: Option<f32>) -> bool {
        let (rect, r) = ui.allocate_exact_size(size, egui::Sense::click());
        let on = self.dock_window_open(tab);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
        let v = ui.visuals();
        if on {
            ui.painter().rect_filled(rect.shrink(1.0), 4.0, v.selection.bg_fill);
        } else if r.hovered() {
            ui.painter().rect_filled(rect.shrink(1.0), 4.0, v.widgets.hovered.weak_bg_fill);
        }
        panel_icon(ui, tab, pos2(rect.center().x, rect.top() + 13.0));
        if let Some(size) = names {
            let ink = if on { v.selection.stroke.color } else { new_ink() };
            let font = hp_app::fonts::name_font(ui.ctx(), size);
            let galley = ui.painter().layout_no_wrap(name.to_owned(), font, ink);
            let at = pos2(rect.center().x - galley.size().x / 2.0, rect.top() + 24.0);
            ui.painter().with_clip_rect(rect.intersect(ui.clip_rect())).galley(at, galley, ink);
        }
        r.on_hover_text(name).clicked()
    }

    /// Every panel that has no button on this right side.
    fn panels_menu(&mut self, ui: &mut Ui) {
        let small = egui::Button::new(RichText::new("⋯")).frame(false).min_size(vec2(20.0, 14.0));
        let button = ui.add(small).on_hover_text(t!("hdock.more_tip"));
        let main: &[Panel] = if self.advanced() { &[] } else { &MAIN_PANELS };
        let mut chosen = None;
        egui::Popup::menu(&button).show(|ui| {
            for (tab, key) in main.iter().chain(&OTHER_PANELS) {
                let mut on = self.dock_window_open(*tab);
                if ui.checkbox(&mut on, t!(*key)).changed() {
                    chosen = Some(*tab);
                    ui.close();
                }
            }
        });
        if let Some(tab) = chosen {
            self.flip_dock_window(tab);
        }
    }
}

pub(crate) const TR: hp_app::i18n::TrTable = &[
    ("hdock.select", "Select:", "Sélection :"),
    ("hdock.texture", "Current texture:", "Texture actuelle :"),
    ("hdock.no_texture", "(none)", "(aucune)"),
    ("hdock.browse", "Browse...", "Parcourir..."),
    ("hdock.replace", "Replace...", "Remplacer..."),
    ("hdock.replace_tip", "Swap this texture for another one in the map", "Échanger cette texture contre une autre dans la map"),
    ("hdock.visgroups", "VisGroups:", "VisGroups :"),
    ("hdock.move", "Move\nselected:", "Déplacer\nla sélection :"),
    ("hdock.to_world", "toWorld", "monde"),
    ("hdock.to_entity", "toEntity", "entité"),
    ("hdock.categories", "Categories:", "Catégories :"),
    ("hdock.objects", "Objects:", "Objets :"),
    ("hdock.entities", "Entities", "Entités"),
    ("hdock.primitives", "Primitives", "Primitives"),
    ("hdock.random_yaw", "Random Yaw", "Lacet aléatoire"),
    ("hdock.random_yaw_tip", "Every new object faces its own way", "Chaque nouvel objet a sa propre direction"),
    ("hdock.create_prefab", "Create Prefab", "Créer un prefab"),
    ("hdock.pick_prefab", "(pick one)", "(choisir)"),
    ("hdock.more", "More panels:", "Autres panneaux :"),
    ("hdock.more_tip", "All other panels of the editor", "Tous les autres panneaux de l'éditeur"),
    ("hdock.particle", "Particle", "Particules"),
    ("hdock.lighting", "Lighting", "Éclairage"),
    ("hdock.tool_options", "Tool options", "Options de l'outil"),
    (
        "hdock.tool_options_tip",
        "Shows or hides the window with the options of this tool",
        "Affiche ou masque la fenêtre des options de cet outil",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_are_clean() {
        assert!(hp_app::i18n::lint_table(TR).is_empty());
    }

    #[test]
    fn every_panel_action_has_a_window_and_every_name_a_text() {
        crate::app::register_all_translations();
        let all: Vec<&Panel> = MAIN_PANELS.iter().chain(&OTHER_PANELS).collect();
        for (_, key) in &all {
            assert!(hp_app::i18n::has_key(key), "{key}");
        }
        let mut found = 0;
        for action in Action::ALL.iter().copied() {
            let Some(key) = dock_key_of(action) else { continue };
            assert!(all.iter().any(|(tab, _)| panel_key(*tab) == key), "{key} opens no window");
            found += 1;
        }
        assert_eq!(found, 10);
    }
}
