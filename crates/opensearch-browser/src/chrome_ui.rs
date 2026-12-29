//! Draws the window around the page: tabs, address bar, connection panel, messages and status.
//!
//! `draw` reads a `ChromeView` and returns the commands the user asked for. It knows nothing
//! about the application, so `examples/chrome.rs` can show it without a page or a network.
//!
//! The frame's colour is the connection the current tab uses: green direct, purple Tor, blue VPN,
//! grey offline. Tabs on another connection keep their own colour.

use eframe::egui::{
    self, text::LayoutJob, Align, Align2, Color32, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Id, Key, Layout, Margin, Modifiers, Pos2, Rect, Response, RichText, Rounding, Sense,
    Shape, Stroke, TextFormat, Theme, Ui, Vec2, WidgetInfo, WidgetType,
};

use crate::search_page::{count, Route};

pub struct TabView {
    pub id: u64,
    pub title: String,
    /// The tab's own connection, `Offline` excepted: that is `ChromeView::offline`.
    pub route: Route,
    pub loading: bool,
}

/// Everything the window shows.
pub struct ChromeView {
    pub tabs: Vec<TabView>,
    pub active: usize,
    pub can_back: bool,
    pub can_forward: bool,
    pub address: String,
    pub offline: bool,
    /// Tor's progress in connecting, from 0 to 1, while it is connecting.
    pub tor_progress: Option<f32>,
    /// `standard`, `safer` or `safest`.
    pub security: String,
    pub letterbox: bool,
    pub web_search: bool,
    pub tor_for_new_tabs: bool,
    pub saved: usize,
    pub error: Option<String>,
    /// A warning about the page, such as a likely scam. Its "Why?" sends `page_alerts`.
    pub alert: Option<String>,
    /// A question the page or browser is waiting on.
    pub prompt: Option<Prompt>,
    /// The current tab shows a website, so page actions apply.
    pub website: bool,
    pub bookmarked: bool,
    /// A VPN proxy is set up, so it can be chosen.
    pub vpn: bool,
    /// A mix network is set up, so it can be chosen.
    pub mixnet: bool,
    pub status: String,
}

/// A question with its answers, each a label and the command it sends. The last is the safe one.
pub struct Prompt {
    pub text: String,
    pub choices: Vec<(String, String)>,
}

impl ChromeView {
    fn route(&self) -> Route {
        if self.offline {
            Route::Offline
        } else {
            self.tabs.get(self.active).map_or(Route::Direct, |t| t.route)
        }
    }
}

/// Panels sit beside the page rather than over it: a page is a separate window that would cover
/// a menu. One is open at a time.
#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Connection,
    Page,
    Menu,
}

/// What the window remembers between frames.
#[derive(Clone, Default)]
struct Memory {
    panel: Option<Panel>,
    address: String,
    editing: bool,
    hint: Option<String>,
}

// Page colours, the same as in assets/ui/base.css.
struct Palette {
    page: Color32,
    ground: Color32,
    field: Color32,
    ink: Color32,
    ink_2: Color32,
    line: Color32,
    line_strong: Color32,
    lamp: Color32,
    danger: Color32,
    danger_ground: Color32,
}

const LIGHT: Palette = Palette {
    page: Color32::from_rgb(0xff, 0xff, 0xff),
    ground: Color32::from_rgb(0xed, 0xf1, 0xef),
    field: Color32::from_rgb(0xff, 0xff, 0xff),
    ink: Color32::from_rgb(0x17, 0x21, 0x1d),
    ink_2: Color32::from_rgb(0x51, 0x60, 0x5a),
    line: Color32::from_rgb(0xd3, 0xdb, 0xd7),
    line_strong: Color32::from_rgb(0x7c, 0x8a, 0x84),
    lamp: Color32::from_rgb(0x0b, 0x5d, 0x46),
    danger: Color32::from_rgb(0xa3, 0x27, 0x1b),
    danger_ground: Color32::from_rgb(0xfb, 0xec, 0xea),
};
const DARK: Palette = Palette {
    page: Color32::from_rgb(0x18, 0x20, 0x1d),
    ground: Color32::from_rgb(0x22, 0x2c, 0x28),
    field: Color32::from_rgb(0x11, 0x18, 0x15),
    ink: Color32::from_rgb(0xe8, 0xee, 0xeb),
    ink_2: Color32::from_rgb(0xa9, 0xb6, 0xb0),
    line: Color32::from_rgb(0x34, 0x40, 0x3b),
    line_strong: Color32::from_rgb(0x6f, 0x7f, 0x78),
    lamp: Color32::from_rgb(0x86, 0xd1, 0xb2),
    danger: Color32::from_rgb(0xf4, 0xa0, 0x96),
    danger_ground: Color32::from_rgb(0x3a, 0x21, 0x1d),
};
const MARK: Color32 = Color32::from_rgb(0xff, 0xe5, 0x6b);
const FRAME_INK: Color32 = Color32::from_rgb(0xf2, 0xf7, 0xf5);
const FRAME_INK_2: Color32 = Color32::from_rgb(0xc9, 0xd6, 0xd0);

struct FrameColors {
    strip: Color32,
    bar: Color32,
    hover: Color32,
}

fn frame_colors(route: Route) -> FrameColors {
    match route {
        Route::Direct => FrameColors {
            strip: Color32::from_rgb(0x07, 0x2f, 0x24),
            bar: Color32::from_rgb(0x0b, 0x46, 0x35),
            hover: Color32::from_rgb(0x17, 0x5a, 0x46),
        },
        Route::Tor => FrameColors {
            strip: Color32::from_rgb(0x33, 0x1b, 0x4c),
            bar: Color32::from_rgb(0x4a, 0x2a, 0x6b),
            hover: Color32::from_rgb(0x5f, 0x3d, 0x82),
        },
        Route::Vpn => FrameColors {
            strip: Color32::from_rgb(0x0a, 0x28, 0x45),
            bar: Color32::from_rgb(0x12, 0x3b, 0x61),
            hover: Color32::from_rgb(0x20, 0x51, 0x7e),
        },
        Route::Mixnet => FrameColors {
            strip: Color32::from_rgb(0x3a, 0x22, 0x08),
            bar: Color32::from_rgb(0x57, 0x34, 0x0f),
            hover: Color32::from_rgb(0x6e, 0x46, 0x19),
        },
        Route::Offline => FrameColors {
            strip: Color32::from_rgb(0x28, 0x2c, 0x2a),
            bar: Color32::from_rgb(0x3b, 0x40, 0x3e),
            hover: Color32::from_rgb(0x50, 0x56, 0x53),
        },
    }
}

fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// Installs the fonts and the light and dark styles. Call once.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let files: [(&str, &'static [u8]); 4] = [
        ("regular", include_bytes!("../assets/fonts/AtkinsonNext-Regular-latin.ttf")),
        ("regular-ext", include_bytes!("../assets/fonts/AtkinsonNext-Regular-latin-ext.ttf")),
        ("semibold", include_bytes!("../assets/fonts/AtkinsonNext-SemiBold-latin.ttf")),
        ("semibold-ext", include_bytes!("../assets/fonts/AtkinsonNext-SemiBold-latin-ext.ttf")),
    ];
    for (name, bytes) in files {
        fonts.font_data.insert(name.to_string(), FontData::from_static(bytes));
    }
    for (family, names) in [
        (FontFamily::Proportional, ["regular", "regular-ext"]),
        (FontFamily::Name("semibold".into()), ["semibold", "semibold-ext"]),
    ] {
        let list = names.iter().map(|n| n.to_string()).chain(fallback.clone()).collect();
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);
    // Pages are light when the system does not say, so the window is too.
    ctx.options_mut(|o| o.fallback_theme = Theme::Light);

    for (theme, p) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] {
        ctx.style_mut_of(theme, |style| {
            let v = &mut style.visuals;
            v.override_text_color = Some(p.ink);
            v.panel_fill = p.page;
            v.extreme_bg_color = p.field;
            v.selection.bg_fill = if theme == Theme::Light { MARK } else { Color32::from_rgb(0x6e, 0x5c, 0x0c) };
            v.selection.stroke = Stroke::new(1.0_f32, p.ink);
            v.text_cursor.stroke = Stroke::new(1.5_f32, p.lamp);
            style.spacing.item_spacing = Vec2::new(4.0, 0.0);
        });
    }
}

/// Draws the window around the page and returns what the user asked for, as app commands.
pub fn draw(ctx: &egui::Context, view: &ChromeView) -> Vec<String> {
    // Fonts installed during a frame are ready in the next one.
    if !ctx.fonts(|f| f.families().contains(&FontFamily::Name("semibold".into()))) {
        ctx.request_repaint();
        return Vec::new();
    }
    let id = Id::new("chrome-memory");
    let mut mem: Memory = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let mut out = Vec::new();
    let hint = mem.hint.take();
    let palette = if ctx.theme() == Theme::Dark { &DARK } else { &LIGHT };
    let colors = frame_colors(view.route());

    shortcuts(ctx, view, &mut out);
    tab_strip(ctx, view, &colors, &mut mem, &mut out);
    toolbar(ctx, view, &colors, palette, &mut mem, &mut out);
    if let Some(error) = &view.error {
        message_bar(ctx, "error", error, &[("Dismiss", "dismiss")], palette.danger_ground, palette.danger, palette, &mut out);
    }
    if let Some(alert) = &view.alert {
        message_bar(ctx, "alert", alert, &[("Why?", "page_alerts")], palette.danger_ground, palette.danger, palette, &mut out);
    }
    if let Some(prompt) = &view.prompt {
        let choices: Vec<_> = prompt.choices.iter().map(|(l, c)| (l.as_str(), c.as_str())).collect();
        message_bar(ctx, "prompt", &prompt.text, &choices, palette.ground, palette.lamp, palette, &mut out);
    }
    status_bar(ctx, view, palette, hint);
    if mem.panel == Some(Panel::Page) && !view.website {
        mem.panel = None;
    }
    match mem.panel {
        Some(Panel::Connection) => connection_panel(ctx, view, palette, &mut out),
        Some(Panel::Page) => page_panel(ctx, view, palette, &mut mem, &mut out),
        Some(Panel::Menu) => menu_panel(ctx, palette, &mut mem, &mut out),
        None => {}
    }
    if ctx.input(|i| i.key_pressed(Key::Escape)) && !mem.editing {
        mem.panel = None;
    }

    ctx.data_mut(|d| d.insert_temp(id, mem));
    out
}

fn shortcuts(ctx: &egui::Context, view: &ChromeView, out: &mut Vec<String>) {
    let mut key = |modifiers, key, command: String| {
        if ctx.input_mut(|i| i.consume_key(modifiers, key)) {
            out.push(command);
        }
    };
    key(Modifiers::COMMAND, Key::T, "new_tab".into());
    key(Modifiers::COMMAND, Key::R, "reload".into());
    key(Modifiers::COMMAND | Modifiers::SHIFT, Key::S, "voice".into());
    key(Modifiers::ALT, Key::ArrowLeft, "back".into());
    key(Modifiers::ALT, Key::ArrowRight, "forward".into());
    if let Some(tab) = view.tabs.get(view.active) {
        key(Modifiers::COMMAND, Key::W, format!("close_tab:{}", tab.id));
        let next = &view.tabs[(view.active + 1) % view.tabs.len()];
        key(Modifiers::CTRL, Key::Tab, format!("switch_tab:{}", next.id));
    }
}

/// Gives a hand-drawn control its name for screen readers, a hint in the status bar (a tooltip
/// would be covered by the page) and a visible keyboard focus.
fn finish(ui: &Ui, resp: &Response, kind: WidgetType, name: &str, hint: &str, mem: &mut Memory) {
    resp.widget_info(|| WidgetInfo::labeled(kind, ui.is_enabled(), name));
    if resp.hovered() || resp.has_focus() {
        mem.hint = Some(hint.to_string());
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect.shrink(1.0), 5.0, Stroke::new(2.0_f32, MARK));
    }
}

fn tab_strip(ctx: &egui::Context, view: &ChromeView, colors: &FrameColors, mem: &mut Memory, out: &mut Vec<String>) {
    let frame = Frame::none().fill(colors.strip).inner_margin(Margin { left: 8.0, right: 8.0, top: 6.0, bottom: 0.0 });
    egui::TopBottomPanel::top("tabs").frame(frame).exact_height(40.0).show_separator_line(false).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let room = ui.available_width() - 150.0;
            let width = (room / view.tabs.len().max(1) as f32 - 2.0).clamp(96.0, 220.0);
            egui::ScrollArea::horizontal()
                .max_width(room)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (i, tab) in view.tabs.iter().enumerate() {
                            draw_tab(ui, tab, i == view.active, view, width, mem, out);
                        }
                    });
                });
            if icon_button(ui, true, "New tab", "New tab (Ctrl+T)", colors, mem, draw_plus) {
                out.push("new_tab".into());
            }
            if text_button(ui, "New Tor tab", "Open a tab that loads pages through Tor", false, colors, mem) {
                out.push("new_tab:tor".into());
            }
        });
    });
}

fn draw_tab(ui: &mut Ui, tab: &TabView, active: bool, view: &ChromeView, width: f32, mem: &mut Memory, out: &mut Vec<String>) {
    let route = if view.offline { Route::Offline } else { tab.route };
    let own = frame_colors(route);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::click());
    let round = Rounding { nw: 6.0, ne: 6.0, sw: 0.0, se: 0.0 };
    let body = if active { rect } else { Rect::from_min_max(rect.min, rect.max - Vec2::new(0.0, 3.0)) };
    if active {
        ui.painter().rect_filled(body, round, own.bar);
    } else if resp.hovered() {
        ui.painter().rect_filled(body, 6.0, own.hover);
    } else if route != view.route() {
        ui.painter().rect_filled(body, 6.0, own.bar);
    }

    let closable = view.tabs.len() > 1 && (active || resp.contains_pointer());
    let text_width = width - 22.0 - if closable { 20.0 } else { 0.0 };
    let color = if active { FRAME_INK } else { FRAME_INK_2 };
    let title = if tab.loading { format!("{}…", tab.title) } else { tab.title.clone() };
    let mut job = LayoutJob::simple_singleline(title, regular(13.5), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(text_width.max(8.0));
    let galley = ui.fonts(|f| f.layout_job(job));
    let at = Pos2::new(rect.left() + 11.0, body.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, color);

    let via = match route {
        Route::Direct => "direct connection",
        Route::Tor => "through Tor",
        Route::Vpn => "through your VPN’s proxy",
        Route::Mixnet => "through the mixnet",
        Route::Offline => "offline",
    };
    let name = format!("{}, {via}", tab.title);
    finish(ui, &resp, WidgetType::SelectableLabel, &name, &name, mem);
    if active && ui.memory(|m| m.data.get_temp::<u64>(Id::new("shown-tab")) != Some(tab.id)) {
        ui.memory_mut(|m| m.data.insert_temp(Id::new("shown-tab"), tab.id));
        resp.scroll_to_me(None);
    }
    if resp.clicked() && !active {
        out.push(format!("switch_tab:{}", tab.id));
    }
    let mut close = resp.middle_clicked();
    if closable {
        let spot = Rect::from_center_size(Pos2::new(rect.right() - 15.0, body.center().y), Vec2::splat(20.0));
        let cross = ui.interact(spot, resp.id.with("close"), Sense::click());
        if cross.hovered() {
            ui.painter().rect_filled(spot, 4.0, if active { own.hover } else { own.strip });
        }
        let s = Stroke::new(1.5_f32, if cross.hovered() { FRAME_INK } else { FRAME_INK_2 });
        let c = spot.center();
        ui.painter().line_segment([c + Vec2::splat(-3.5), c + Vec2::splat(3.5)], s);
        ui.painter().line_segment([c + Vec2::new(3.5, -3.5), c + Vec2::new(-3.5, 3.5)], s);
        finish(ui, &cross, WidgetType::Button, &format!("Close {}", tab.title), "Close tab (Ctrl+W)", mem);
        close |= cross.clicked();
    }
    if close {
        out.push(format!("close_tab:{}", tab.id));
    }
}

fn toolbar(ctx: &egui::Context, view: &ChromeView, colors: &FrameColors, p: &Palette, mem: &mut Memory, out: &mut Vec<String>) {
    let frame = Frame::none().fill(colors.bar).inner_margin(Margin::symmetric(8.0, 7.0));
    egui::TopBottomPanel::top("toolbar").frame(frame).exact_height(48.0).show_separator_line(false).show(ctx, |ui| {
        ui.horizontal_centered(|ui| {
            if icon_button(ui, view.can_back, "Back", "Back (Alt+Left)", colors, mem, draw_back) {
                out.push("back".into());
            }
            if icon_button(ui, view.can_forward, "Forward", "Forward (Alt+Right)", colors, mem, draw_forward) {
                out.push("forward".into());
            }
            if view.tabs.get(view.active).is_some_and(|t| t.loading) {
                if icon_button(ui, true, "Stop", "Stop loading", colors, mem, draw_cross) {
                    out.push("stop".into());
                }
            } else if icon_button(ui, true, "Reload", "Reload (Ctrl+R)", colors, mem, draw_reload) {
                out.push("reload".into());
            }
            if icon_button(ui, true, "Home", "Home", colors, mem, draw_home) {
                out.push("home".into());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let open = mem.panel == Some(Panel::Menu);
                if text_button(ui, "Menu", "Everything else in OpenSearch", open, colors, mem) {
                    mem.panel = if open { None } else { Some(Panel::Menu) };
                }
                if text_button(ui, "Library", "Pages and files you can search offline", false, colors, mem) {
                    out.push("open_index".into());
                }
                if view.website {
                    let open = mem.panel == Some(Panel::Page);
                    if text_button(ui, "This page", "Save, read or check this page", open, colors, mem) {
                        mem.panel = if open { None } else { Some(Panel::Page) };
                    }
                }
                ui.add_space(4.0);
                address_bar(ui, view, colors, p, mem, out);
            });
        });
    });
}

fn address_bar(ui: &mut Ui, view: &ChromeView, colors: &FrameColors, p: &Palette, mem: &mut Memory, out: &mut Vec<String>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width() - 4.0, 34.0), Sense::hover());
    let edit_id = Id::new("address");
    let focused = ui.memory(|m| m.has_focus(edit_id));
    ui.painter().rect(rect, 6.0, p.field, if focused { Stroke::new(2.0_f32, MARK) } else { Stroke::NONE });

    // The connection, which opens the panel.
    let panel_open = mem.panel == Some(Panel::Connection);
    let route = view.route();
    let label = match route {
        Route::Direct => "Direct",
        Route::Tor => "Tor",
        Route::Vpn => "VPN",
        Route::Mixnet => "Mixnet",
        Route::Offline => "Offline",
    };
    let galley = ui.painter().layout_no_wrap(label.to_string(), semibold(13.5), FRAME_INK);
    let button = Rect::from_min_size(rect.min + Vec2::splat(4.0), Vec2::new(galley.size().x + 34.0, 26.0));
    let resp = ui.interact(button, Id::new("connection"), Sense::click());
    let fill = if resp.hovered() || panel_open { colors.hover } else { colors.bar };
    ui.painter().rect_filled(button, 4.0, fill);
    ui.painter().galley(Pos2::new(button.left() + 10.0, button.center().y - galley.size().y / 2.0), galley, FRAME_INK);
    let c = Pos2::new(button.right() - 13.0, button.center().y);
    let up = if panel_open { -1.0 } else { 1.0 };
    ui.painter().add(Shape::line(
        vec![c + Vec2::new(-3.5, -1.75 * up), c + Vec2::new(0.0, 1.75 * up), c + Vec2::new(3.5, -1.75 * up)],
        Stroke::new(1.5_f32, FRAME_INK),
    ));
    finish(ui, &resp, WidgetType::Button, &format!("Connection: {label}"), "Change the connection and what is blocked", mem);
    if resp.clicked() {
        mem.panel = if panel_open { None } else { Some(Panel::Connection) };
    }

    // The address, with the site's name darker than the rest so a lookalike is easier to spot.
    if !mem.editing {
        mem.address = view.address.clone();
    }
    let mut layouter = |ui: &Ui, text: &str, _wrap: f32| {
        let mut job = LayoutJob::default();
        let (start, end) = site_range(text);
        for (part, color) in [(&text[..start], p.ink_2), (&text[start..end], p.ink), (&text[end..], p.ink_2)] {
            if !part.is_empty() {
                job.append(part, 0.0, TextFormat::simple(regular(15.0), color));
            }
        }
        if text.is_empty() {
            job.append("", 0.0, TextFormat::simple(regular(15.0), p.ink));
        }
        ui.fonts(|f| f.layout_job(job))
    };
    let area = Rect::from_min_max(Pos2::new(button.right() + 10.0, rect.top()), rect.max - Vec2::new(10.0, 0.0));
    let edit = egui::TextEdit::singleline(&mut mem.address)
        .id(edit_id)
        .frame(false)
        .margin(Margin::ZERO)
        .desired_width(area.width())
        .vertical_align(Align::Center)
        .min_size(area.size())
        .hint_text(RichText::new("Search or enter an address").font(regular(15.0)).color(p.ink_2))
        .layouter(&mut layouter);
    let resp = ui.put(area, edit);
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, "Address and search"));

    if ui.ctx().input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::L)) {
        resp.request_focus();
    }
    if resp.gained_focus() {
        mem.editing = true;
        out.push("focus_chrome".into());
        // The whole address is selected, ready to be replaced.
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit_id) {
            let end = egui::text::CCursor::new(mem.address.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
            state.store(ui.ctx(), edit_id);
        }
    }
    if resp.lost_focus() {
        mem.editing = false;
        if ui.input(|i| i.key_pressed(Key::Enter)) && !mem.address.trim().is_empty() {
            out.push(format!("go:{}", mem.address.trim()));
        }
    }
}

/// Where the site's name sits in an address, or the whole text when it is not a web address.
fn site_range(text: &str) -> (usize, usize) {
    let Some(start) = ["https://", "http://"].iter().find(|s| text.starts_with(**s)).map(|s| s.len()) else {
        return (0, text.len());
    };
    let end = text[start..].find(['/', '?', '#']).map_or(text.len(), |at| start + at);
    // Anything before an @ is a user name, a common way to disguise the real site.
    let start = text[start..end].rfind('@').map_or(start, |at| start + at + 1);
    (start, end)
}

#[allow(clippy::too_many_arguments)]
fn message_bar(
    ctx: &egui::Context,
    id: &str,
    text: &str,
    choices: &[(&str, &str)],
    ground: Color32,
    accent: Color32,
    p: &Palette,
    out: &mut Vec<String>,
) {
    let frame = Frame::none().fill(ground).inner_margin(Margin::symmetric(16.0, 9.0));
    let show = |ui: &mut Ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            for (label, command) in choices.iter().rev() {
                let button = egui::Button::new(RichText::new(*label).font(semibold(14.5)).color(accent)).frame(false);
                if ui.add(button).clicked() {
                    out.push(command.to_string());
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
                ui.label(RichText::new(text).font(regular(14.5)).color(p.ink));
            });
        });
    };
    egui::TopBottomPanel::top(id.to_string()).frame(frame).show_separator_line(false).show(ctx, show);
}

fn status_bar(ctx: &egui::Context, view: &ChromeView, p: &Palette, hint: Option<String>) {
    let frame = Frame::none().fill(p.page).inner_margin(Margin::symmetric(12.0, 0.0));
    egui::TopBottomPanel::bottom("status").frame(frame).exact_height(26.0).show_separator_line(false).show(ctx, |ui| {
        let top = ui.max_rect().expand2(Vec2::new(12.0, 0.0));
        ui.painter().hline(top.x_range(), top.top(), Stroke::new(1.0_f32, p.line));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let right = match view.tor_progress {
                Some(done) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                    format!("Connecting to Tor, {:.0}%", done * 100.0)
                }
                None => format!("{} in library", count(view.saved, "page", "pages")),
            };
            ui.label(RichText::new(right).font(regular(12.5)).color(p.ink_2));
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let left = hint.unwrap_or_else(|| view.status.clone());
                ui.add(egui::Label::new(RichText::new(left).font(regular(12.5)).color(p.ink_2)).truncate());
            });
        });
    });
}

/// A panel on one side of the page, scrolling when the window is short.
fn side_panel(ctx: &egui::Context, right: bool, width: f32, p: &Palette, content: impl FnOnce(&mut Ui)) {
    let frame = Frame::none().fill(p.page).inner_margin(Margin::symmetric(20.0, 0.0));
    let panel = if right { egui::SidePanel::right("right-panel") } else { egui::SidePanel::left("left-panel") };
    let shown = panel.frame(frame).exact_width(width).resizable(false).show_separator_line(false).show(ctx, |ui| {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.add_space(18.0);
            content(ui);
            ui.add_space(18.0);
        });
    });
    let edge = shown.response.rect;
    let x = if right { edge.left() + 0.5 } else { edge.right() - 0.5 };
    ctx.layer_painter(egui::LayerId::background()).vline(x, edge.y_range(), Stroke::new(1.0_f32, p.line));
}

fn page_panel(ctx: &egui::Context, view: &ChromeView, p: &Palette, mem: &mut Memory, out: &mut Vec<String>) {
    let bookmark = if view.bookmarked { "Remove bookmark" } else { "Bookmark" };
    let groups: [(&str, &[(&str, &str)]); 3] = [
        ("Keep", &[(bookmark, "bookmark"), ("Save to library", "save_page"), ("Earlier versions", "versions")]),
        (
            "Read",
            &[
                ("Reader view", "reader"),
                ("Read aloud", "read_aloud"),
                ("Summarise, explain or translate", "page_help"),
                ("Compare open tabs", "compare_tabs"),
            ],
        ),
        ("Check", &[("What this site tried to collect", "report")]),
    ];
    links(ctx, &groups, p, mem, out);
}

fn menu_panel(ctx: &egui::Context, p: &Palette, mem: &mut Memory, out: &mut Vec<String>) {
    let groups: [(&str, &[(&str, &str)]); 4] = [
        (
            "Your pages",
            &[
                ("Library", "open_index"),
                ("Pages you’ve read", "go:opensearch://memory"),
                ("Bookmarks", "go:opensearch://bookmarks"),
                ("Projects", "go:opensearch://projects"),
                ("Saved for offline", "go:opensearch://offline"),
                ("Ask your library", "go:opensearch://ask"),
                ("Assistant", "go:opensearch://assistant"),
                ("Spoken commands", "go:opensearch://voice"),
                ("Proof of age", "go:opensearch://age"),
                ("Mixnet", "go:opensearch://mixnet"),
            ],
        ),
        (
            "Privacy",
            &[
                ("Vault", "open_vault"),
                ("Passwords", "go:opensearch://passwords"),
                ("Personas", "go:opensearch://personas"),
                ("Connections made", "go:opensearch://receipt"),
                ("Leak check", "go:opensearch://leaks"),
            ],
        ),
        (
            "Bring in and send",
            &[("Import", "go:opensearch://import"), ("Nearby devices", "go:opensearch://nearby")],
        ),
        ("OpenSearch", &[("Settings", "go:opensearch://settings"), ("Add-ons", "go:opensearch://addons"), ("Setup", "open_welcome")]),
    ];
    links(ctx, &groups, p, mem, out);
}

/// Grouped rows that each send a command and close the panel.
fn links(ctx: &egui::Context, groups: &[(&str, &[(&str, &str)])], p: &Palette, mem: &mut Memory, out: &mut Vec<String>) {
    side_panel(ctx, true, 280.0, p, |ui| {
        for (i, (title, rows)) in groups.iter().enumerate() {
            if i > 0 {
                ui.add_space(16.0);
            }
            ui.label(RichText::new(*title).font(semibold(16.0)).color(p.ink));
            ui.add_space(2.0);
            for (label, command) in *rows {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
                let row = rect.expand2(Vec2::new(8.0, 0.0));
                if resp.hovered() {
                    ui.painter().rect_filled(row, 5.0, p.ground);
                }
                if resp.has_focus() {
                    ui.painter().rect_stroke(row.shrink(1.0), 5.0, Stroke::new(2.0_f32, p.lamp));
                }
                ui.painter().text(rect.left_center(), Align2::LEFT_CENTER, *label, regular(14.5), p.ink);
                resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, *label));
                if resp.clicked() {
                    out.push(command.to_string());
                    mem.panel = None;
                }
            }
        }
    });
}

fn connection_panel(ctx: &egui::Context, view: &ChromeView, p: &Palette, out: &mut Vec<String>) {
    side_panel(ctx, false, 330.0, p, |ui| {
            heading(ui, "Connection", p);
            let route = match view.route() {
                Route::Direct => "direct",
                Route::Tor => "tor",
                Route::Vpn => "vpn",
                Route::Mixnet => "mixnet",
                Route::Offline => "offline",
            };
            for (value, name, effect) in [
                ("direct", "Direct", "Fastest. Your provider sees which sites you visit, and sites see your IP address."),
                ("tor", "Tor", "Slower. Sites see a Tor address instead of yours."),
                ("vpn", "VPN", "Through your VPN’s proxy. Sites see its address instead of yours."),
                ("mixnet", "Mixnet", "Slowest. Also hides from someone who watches your line when you send something."),
                ("offline", "Offline", "Nothing is sent, from any tab."),
            ] {
                if (value == "vpn" && !view.vpn) || (value == "mixnet" && !view.mixnet) {
                    continue;
                }
                if option(ui, Kind::Radio, value == route, name, effect, p) {
                    out.push(format!("set_mode:{value}"));
                }
            }
            ui.add_space(20.0);
            heading(ui, "Blocking", p);
            for (value, name, effect) in [
                ("standard", "Standard", "Ads, trackers and pop-up windows."),
                ("safer", "Safer", "Also 3D graphics and audio features that can identify you."),
                ("safest", "Safest", "Also scripts. Pages show as plain text."),
            ] {
                if option(ui, Kind::Radio, value == view.security, name, effect, p) {
                    out.push(format!("set_sec:{value}"));
                }
            }
            ui.add_space(20.0);
            heading(ui, "Also", p);
            for (key, on, name, effect) in [
                ("letterbox", view.letterbox, "Hide my window size", "Rounds the page size, which sites can use to recognise you."),
                ("web_search", view.web_search, "Search the web too", "When off, only your library is searched."),
                ("tor_default", view.tor_for_new_tabs, "Open new tabs in Tor", ""),
            ] {
                if option(ui, Kind::Check, on, name, effect, p) {
                    out.push(format!("{key}:{}", if on { "off" } else { "on" }));
                }
            }
    });
}

fn heading(ui: &mut Ui, text: &str, p: &Palette) {
    ui.label(RichText::new(text).font(semibold(16.0)).color(p.ink));
    ui.add_space(4.0);
}

#[derive(PartialEq)]
enum Kind {
    Radio,
    Check,
}

/// A choice with its effect written under it. The whole row can be clicked.
fn option(ui: &mut Ui, kind: Kind, on: bool, name: &str, effect: &str, p: &Palette) -> bool {
    let width = ui.available_width();
    let left = 28.0;
    let title = ui.painter().layout_no_wrap(name.to_string(), semibold(14.5), p.ink);
    let detail = (!effect.is_empty())
        .then(|| ui.painter().layout(effect.to_string(), regular(13.5), p.ink_2, width - left));
    let height = title.size().y + detail.as_ref().map_or(0.0, |d| d.size().y + 2.0) + 14.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let painter = ui.painter();
    let c = Pos2::new(rect.left() + 9.0, rect.top() + 7.0 + title.size().y / 2.0);
    let edge = Stroke::new(1.5_f32, if on || resp.hovered() { p.lamp } else { p.line_strong });
    if kind == Kind::Radio {
        painter.circle(c, 7.5, p.field, edge);
        if on {
            painter.circle_filled(c, 4.0, p.lamp);
        }
    } else {
        let square = Rect::from_center_size(c, Vec2::splat(15.0));
        painter.rect(square, 3.0, if on { p.lamp } else { p.field }, edge);
        if on {
            let tick = vec![c + Vec2::new(-3.5, 0.2), c + Vec2::new(-1.0, 2.8), c + Vec2::new(3.8, -2.8)];
            painter.add(Shape::line(tick, Stroke::new(1.8_f32, p.page)));
        }
    }
    let at = rect.min + Vec2::new(left, 7.0);
    let below = title.size().y + 2.0;
    painter.galley(at, title, p.ink);
    if let Some(detail) = detail {
        painter.galley(at + Vec2::new(0.0, below), detail, p.ink_2);
    }
    painter.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0_f32, p.line));
    if resp.has_focus() {
        painter.rect_stroke(rect.shrink(1.0), 4.0, Stroke::new(2.0_f32, p.lamp));
    }
    let role = if kind == Kind::Radio { WidgetType::RadioButton } else { WidgetType::Checkbox };
    resp.widget_info(|| WidgetInfo::selected(role, true, on, format!("{name}. {effect}")));
    resp.clicked() && !(kind == Kind::Radio && on)
}

fn text_button(ui: &mut Ui, label: &str, hint: &str, active: bool, colors: &FrameColors, mem: &mut Memory) -> bool {
    let galley = ui.painter().layout_no_wrap(label.to_string(), regular(14.0), FRAME_INK);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 20.0, 30.0), Sense::click());
    if resp.hovered() || active {
        ui.painter().rect_filled(rect, 5.0, colors.hover);
    }
    ui.painter().galley(Align2::CENTER_CENTER.anchor_size(rect.center(), galley.size()).min, galley, FRAME_INK);
    finish(ui, &resp, WidgetType::Button, label, hint, mem);
    resp.clicked()
}

fn icon_button(
    ui: &mut Ui,
    enabled: bool,
    name: &str,
    hint: &str,
    colors: &FrameColors,
    mem: &mut Memory,
    icon: fn(&egui::Painter, Pos2, Stroke),
) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(32.0, 30.0), sense);
    if enabled && resp.hovered() {
        ui.painter().rect_filled(rect, 5.0, colors.hover);
    }
    let color = if enabled { FRAME_INK } else { FRAME_INK.gamma_multiply(0.35) };
    icon(ui.painter(), rect.center(), Stroke::new(1.6_f32, color));
    finish(ui, &resp, WidgetType::Button, name, hint, mem);
    enabled && resp.clicked()
}

fn line(p: &egui::Painter, c: Pos2, s: Stroke, points: &[(f32, f32)]) {
    p.add(Shape::line(points.iter().map(|(x, y)| c + Vec2::new(*x, *y)).collect(), s));
}

fn draw_back(p: &egui::Painter, c: Pos2, s: Stroke) {
    line(p, c, s, &[(6.0, 0.0), (-6.0, 0.0)]);
    line(p, c, s, &[(-1.0, -5.0), (-6.0, 0.0), (-1.0, 5.0)]);
}

fn draw_forward(p: &egui::Painter, c: Pos2, s: Stroke) {
    line(p, c, s, &[(-6.0, 0.0), (6.0, 0.0)]);
    line(p, c, s, &[(1.0, -5.0), (6.0, 0.0), (1.0, 5.0)]);
}

fn draw_reload(p: &egui::Painter, c: Pos2, s: Stroke) {
    let r = 5.8;
    let arc = (0..=28)
        .map(|i| {
            let a = -0.35 - (i as f32 / 28.0) * 5.1;
            c + Vec2::new(r * a.cos(), r * a.sin())
        })
        .collect();
    p.add(Shape::line(arc, s));
    line(p, c, s, &[(6.2, -6.2), (5.6, -1.9), (1.4, -2.4)]);
}

fn draw_home(p: &egui::Painter, c: Pos2, s: Stroke) {
    line(p, c, s, &[(-6.8, 0.2), (0.0, -6.0), (6.8, 0.2)]);
    line(p, c, s, &[(-4.8, -1.4), (-4.8, 5.8), (4.8, 5.8), (4.8, -1.4)]);
}

fn draw_plus(p: &egui::Painter, c: Pos2, s: Stroke) {
    line(p, c, s, &[(-5.5, 0.0), (5.5, 0.0)]);
    line(p, c, s, &[(0.0, -5.5), (0.0, 5.5)]);
}

fn draw_cross(p: &egui::Painter, c: Pos2, s: Stroke) {
    line(p, c, s, &[(-4.8, -4.8), (4.8, 4.8)]);
    line(p, c, s, &[(4.8, -4.8), (-4.8, 4.8)]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(text: &str) -> &str {
        let (start, end) = site_range(text);
        &text[start..end]
    }

    #[test]
    fn the_real_site_is_the_part_that_stands_out() {
        assert_eq!(site("https://example.org/bank.com/login"), "example.org");
        assert_eq!(site("https://bank.com@evil.example/login"), "evil.example");
        assert_eq!(site("https://example.org?next=bank.com"), "example.org");
        assert_eq!(site("tide table"), "tide table");
        assert_eq!(site(""), "");
    }
}
