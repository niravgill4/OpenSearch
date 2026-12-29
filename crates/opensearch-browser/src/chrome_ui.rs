//! Draws the window around the page: tabs, address bar, side panels and messages.
//!
//! `draw` reads a `ChromeView` and returns the commands the user asked for. It knows nothing
//! about the application, so `examples/chrome.rs` can show it without a page or a network.
//!
//! The window has no system frame: it draws its own buttons, and is moved by the space beside
//! the tabs. Everything lies on one lavender ground, the same as the browser's own pages. The
//! current tab says which connection it uses: black direct, violet Tor, mint VPN, yellow mixnet, grey offline.

use eframe::egui::{
    self, text::LayoutJob, viewport::ResizeDirection, Align, Align2, Color32, CursorIcon, FontData,
    FontDefinitions, FontFamily, FontId, Frame, Id, Key, Layout, Margin, Modifiers, Pos2, Rect,
    Response, RichText, Sense, Stroke, TextFormat, Theme, Ui, Vec2, ViewportCommand,
    WidgetInfo, WidgetType,
};

use crate::motion;
use crate::search_page::Route;

pub struct TabView {
    pub id: u64,
    pub title: String,
    /// The tab's own connection, `Offline` excepted: that is `ChromeView::offline`.
    pub route: Route,
    pub loading: bool,
    /// When the page was asked for, and whether a website has begun to answer since.
    pub asked: std::time::Instant,
    pub answered: bool,
}

/// Everything the window shows.
#[cfg_attr(test, derive(Default))]
pub struct ChromeView {
    pub tabs: Vec<TabView>,
    pub active: usize,
    pub can_back: bool,
    pub can_forward: bool,
    pub address: String,
    pub offline: bool,
    /// Tor's progress in connecting, from 0 to 1, while it is connecting.
    pub tor_progress: Option<f32>,
    /// `standard`, `safer`, `safest` or `text`.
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

/// Space around the page, where the window is resized: a page covers whatever is under it.
pub const EDGE: f32 = 6.0;
/// Space beside the tiles, the same as on the browser's own pages.
const SIDE: f32 = 20.0;

// Colours, the same as in assets/ui/base.css.
struct Palette {
    page: Color32,
    tile: Color32,
    ground: Color32,
    ink: Color32,
    ink_2: Color32,
    line_strong: Color32,
    violet: Color32,
}

const LIGHT: Palette = Palette {
    page: Color32::from_rgb(0xe9, 0xe6, 0xf0),
    tile: Color32::WHITE,
    ground: Color32::from_rgb(0xf0, 0xee, 0xf5),
    ink: BLACK,
    ink_2: Color32::from_rgb(0x5d, 0x5b, 0x68),
    line_strong: Color32::from_rgb(0x85, 0x82, 0x93),
    violet: VIOLET,
};
const DARK: Palette = Palette {
    page: Color32::from_rgb(0x15, 0x14, 0x1b),
    tile: Color32::from_rgb(0x24, 0x22, 0x2d),
    ground: Color32::from_rgb(0x33, 0x30, 0x3f),
    ink: Color32::from_rgb(0xf1, 0xef, 0xf6),
    ink_2: Color32::from_rgb(0xb6, 0xb2, 0xc3),
    line_strong: Color32::from_rgb(0x8a, 0x86, 0x9a),
    violet: Color32::from_rgb(0xb7, 0xa9, 0xff),
};
const BLACK: Color32 = Color32::from_rgb(0x17, 0x18, 0x1c);
const VIOLET: Color32 = Color32::from_rgb(0x5b, 0x3d, 0xf0);
const YELLOW: Color32 = Color32::from_rgb(0xff, 0xd4, 0x3b);
const CORAL: Color32 = Color32::from_rgb(0xff, 0x7a, 0x59);
const MINT: Color32 = Color32::from_rgb(0xa8, 0xe6, 0xc1);
const GREY: Color32 = Color32::from_rgb(0x5d, 0x5b, 0x68);

/// The fill and text colour that stand for a connection.
fn route_colors(route: Route, p: &Palette) -> (Color32, Color32) {
    match route {
        Route::Direct => (p.ink, p.tile),
        Route::Tor => (VIOLET, Color32::WHITE),
        Route::Vpn => (MINT, BLACK),
        Route::Mixnet => (YELLOW, BLACK),
        Route::Offline => (GREY, Color32::WHITE),
    }
}

/// Characters of the Phosphor font, which holds only the ones used.
mod icon {
    pub const BACK: &str = "\u{e058}";
    pub const FORWARD: &str = "\u{e06c}";
    pub const RELOAD: &str = "\u{e036}";
    pub const CLOSE: &str = "\u{e4f6}";
    pub const PLUS: &str = "\u{e3d4}";
    pub const MINIMISE: &str = "\u{e32a}";
    pub const MAXIMISE: &str = "\u{e45e}";
    pub const RESTORE: &str = "\u{e1cc}";
    pub const HOME: &str = "\u{e2c2}";
    pub const DIRECT: &str = "\u{e28e}";
    pub const TOR: &str = "\u{e58e}";
    pub const VPN: &str = "\u{e40c}";
    pub const MIXNET: &str = "\u{e422}";
    pub const OFFLINE: &str = "\u{e53c}";
    pub const CHECK: &str = "\u{e182}";
    pub const DOWN: &str = "\u{e136}";
}

fn route_icon(route: Route) -> &'static str {
    match route {
        Route::Direct => icon::DIRECT,
        Route::Tor => icon::TOR,
        Route::Vpn => icon::VPN,
        Route::Mixnet => icon::MIXNET,
        Route::Offline => icon::OFFLINE,
    }
}

fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

fn icons(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// Installs the fonts and the light and dark styles. Call once.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let files: [(&str, &'static [u8], FontFamily); 3] = [
        ("medium", include_bytes!("../assets/fonts/Onest-Medium.ttf"), FontFamily::Proportional),
        ("semibold", include_bytes!("../assets/fonts/Onest-SemiBold.ttf"), FontFamily::Name("semibold".into())),
        ("icons", include_bytes!("../assets/fonts/Phosphor.ttf"), FontFamily::Name("icons".into())),
    ];
    for (name, bytes, family) in files {
        fonts.font_data.insert(name.to_string(), FontData::from_static(bytes));
        fonts.families.insert(family, [name.to_string()].into_iter().chain(fallback.clone()).collect());
    }
    ctx.set_fonts(fonts);
    // Pages are light when the system does not say, so the window is too.
    ctx.options_mut(|o| o.fallback_theme = Theme::Light);

    for (theme, p) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] {
        ctx.style_mut_of(theme, |style| {
            let v = &mut style.visuals;
            v.override_text_color = Some(p.ink);
            v.panel_fill = p.page;
            v.extreme_bg_color = p.tile;
            v.selection.bg_fill = if theme == Theme::Light { YELLOW } else { VIOLET };
            v.selection.stroke = Stroke::new(1.0_f32, p.ink);
            v.text_cursor.stroke = Stroke::new(1.5_f32, p.violet);
            style.spacing.item_spacing = Vec2::new(4.0, 0.0);
        });
    }
}

/// Draws the window around the page and returns what the user asked for, as app commands.
pub fn draw(ctx: &egui::Context, view: &ChromeView) -> Vec<String> {
    // Fonts installed during a frame are ready in the next one.
    if !ctx.fonts(|f| f.families().contains(&FontFamily::Name("icons".into()))) {
        ctx.request_repaint();
        return Vec::new();
    }
    let id = Id::new("chrome-memory");
    let mut mem: Memory = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    let mut out = Vec::new();
    // What the pointer is over is known only once everything is drawn, so it shows a frame later.
    let hint = mem.hint.take();
    let p = if ctx.theme() == Theme::Dark { &DARK } else { &LIGHT };

    // Shows around the tiles in the window.
    ctx.layer_painter(egui::LayerId::background()).rect_filled(ctx.screen_rect(), 0.0, p.page);
    resize_edges(ctx);
    shortcuts(ctx, view, &mut out);
    tab_strip(ctx, view, p, &mut mem, &mut out);
    toolbar(ctx, view, p, hint, &mut mem, &mut out);
    if let Some(error) = &view.error {
        message(ctx, "error", error, &[("Dismiss", "dismiss")], CORAL, &mut out);
    }
    if let Some(alert) = &view.alert {
        message(ctx, "alert", alert, &[("Why?", "page_alerts")], CORAL, &mut out);
    }
    if let Some(prompt) = &view.prompt {
        let choices: Vec<_> = prompt.choices.iter().map(|(l, c)| (l.as_str(), c.as_str())).collect();
        message(ctx, "prompt", &prompt.text, &choices, YELLOW, &mut out);
    }
    if mem.panel == Some(Panel::Page) && !view.website {
        mem.panel = None;
    }
    match mem.panel {
        Some(Panel::Connection) => connection_panel(ctx, view, p, &mut out),
        Some(Panel::Page) => page_panel(ctx, view, p, &mut mem, &mut out),
        Some(Panel::Menu) => menu_panel(ctx, p, &mut mem, &mut out),
        None => {}
    }
    if ctx.input(|i| i.key_pressed(Key::Escape)) && !mem.editing {
        mem.panel = None;
    }

    ctx.data_mut(|d| d.insert_temp(id, mem));
    out
}

fn is_maximised(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.viewport().maximized.unwrap_or(false))
}

/// Where the page goes in what the window leaves free. A website in a maximised window reaches
/// the edges of the screen; otherwise the edges stay free for resizing.
pub fn page_area(ctx: &egui::Context, website: bool) -> Rect {
    let free = ctx.available_rect();
    if website && is_maximised(ctx) {
        return free;
    }
    Rect::from_min_max(free.min + Vec2::new(EDGE, 0.0), free.max - Vec2::splat(EDGE))
}

/// Resizes the window from its edges, which a window without a system frame has to do itself.
fn resize_edges(ctx: &egui::Context) {
    if is_maximised(ctx) {
        return;
    }
    let Some(at) = ctx.input(|i| i.pointer.latest_pos()) else { return };
    let window = ctx.screen_rect();
    let near = |distance: f32| (0.0..EDGE).contains(&distance);
    let (left, right) = (near(at.x - window.left()), near(window.right() - at.x));
    let (top, bottom) = (near(at.y - window.top()), near(window.bottom() - at.y));
    let (direction, cursor) = match (left, right, top, bottom) {
        (true, _, true, _) => (ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest),
        (_, true, true, _) => (ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast),
        (true, _, _, true) => (ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest),
        (_, true, _, true) => (ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast),
        (true, ..) => (ResizeDirection::West, CursorIcon::ResizeWest),
        (_, true, ..) => (ResizeDirection::East, CursorIcon::ResizeEast),
        (_, _, true, _) => (ResizeDirection::North, CursorIcon::ResizeNorth),
        (.., true) => (ResizeDirection::South, CursorIcon::ResizeSouth),
        _ => return,
    };
    ctx.set_cursor_icon(cursor);
    if ctx.input(|i| i.pointer.primary_pressed()) {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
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

/// Gives a hand-drawn control its name for screen readers, a hint in the address bar (a tooltip
/// would be covered by the page) and a visible keyboard focus.
fn finish(ui: &Ui, resp: &Response, kind: WidgetType, name: &str, hint: &str, p: &Palette, mem: &mut Memory) {
    resp.widget_info(|| WidgetInfo::labeled(kind, ui.is_enabled(), name));
    if resp.hovered() || resp.has_focus() {
        mem.hint = Some(hint.to_string());
    }
    focus_ring(ui, resp, resp.rect, p);
}

fn focus_ring(ui: &Ui, resp: &Response, rect: Rect, p: &Palette) {
    if resp.has_focus() {
        ui.painter().rect_stroke(rect.shrink(1.0), rect.height().min(40.0) / 2.0, Stroke::new(2.5_f32, p.violet));
    }
}

fn tab_strip(ctx: &egui::Context, view: &ChromeView, p: &Palette, mem: &mut Memory, out: &mut Vec<String>) {
    let frame = Frame::none().fill(p.page).inner_margin(Margin { left: SIDE, right: SIDE - 6.0, top: 6.0, bottom: 0.0 });
    egui::TopBottomPanel::top("tabs").frame(frame).exact_height(50.0).show_separator_line(false).show(ctx, |ui| {
        // Behind everything else, so that only the free space moves the window.
        let free = ui.interact(ui.max_rect(), Id::new("move-window"), Sense::click_and_drag());
        if free.double_clicked() {
            ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximised(ctx)));
        } else if free.drag_started_by(egui::PointerButton::Primary) {
            // Only a window that has the keyboard may be moved, and the page may have it.
            out.push("focus_chrome".into());
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }
        ui.horizontal_centered(|ui| {
            // Beside the tabs: two buttons, some space to drag, and the window's own buttons.
            let room = ui.available_width() - 76.0 - 60.0 - 126.0;
            let most = (room / view.tabs.len().max(1) as f32 - 4.0).clamp(136.0, 230.0);
            egui::ScrollArea::horizontal()
                .max_width(room)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal_centered(|ui| {
                        for (i, tab) in view.tabs.iter().enumerate() {
                            draw_tab(ui, tab, i == view.active, view, most, p, mem, out);
                        }
                    });
                });
            if icon_button(ui, true, icon::PLUS, "New tab", "New tab (Ctrl+T)", p, mem) {
                out.push("new_tab".into());
            }
            if icon_button(ui, true, icon::TOR, "New Tor tab", "New tab through Tor", p, mem) {
                out.push("new_tab:tor".into());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, true, icon::CLOSE, "Close window", "Close OpenSearch", p, mem) {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                let big = is_maximised(ctx);
                let (glyph, name) = if big { (icon::RESTORE, "Restore window") } else { (icon::MAXIMISE, "Maximise window") };
                if icon_button(ui, true, glyph, name, name, p, mem) {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!big));
                }
                if icon_button(ui, true, icon::MINIMISE, "Minimise window", "Minimise window", p, mem) {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                }
            });
        });
    });
}

/// A tab is as wide as its title, up to `most`.
#[allow(clippy::too_many_arguments)]
fn draw_tab(ui: &mut Ui, tab: &TabView, active: bool, view: &ChromeView, most: f32, p: &Palette, mem: &mut Memory, out: &mut Vec<String>) {
    let route = if view.offline { Route::Offline } else { tab.route };
    let (fill, on_fill) = route_colors(route, p);
    let color = if active { on_fill } else { p.ink };
    // The connection is also a picture, for people who do not see the colours apart.
    let marked = matches!(route, Route::Tor | Route::Vpn | Route::Mixnet);
    let left = if marked { 38.0 } else { 17.0 };
    let closable = view.tabs.len() > 1;
    let right = if closable { 34.0 } else { 17.0 };

    let left = if tab.loading { 38.0 } else { left };
    let key = Id::new(("tab", tab.id));
    let color = motion::tint(ui.ctx(), key.with("ink"), color);
    let mut job = LayoutJob::simple_singleline(tab.title.clone(), medium(14.0), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width((most - left - right).max(12.0));
    let galley = ui.fonts(|f| f.layout_job(job));
    // A new tab grows out of the strip, and the others make room.
    let width = motion::glide_from(ui.ctx(), key.with("width"), 36.0, left + galley.size().x + right);
    let (mut rect, resp) = ui.allocate_exact_size(Vec2::new(width, 36.0), Sense::click());
    // When one closes, the rest slide into its place.
    let start = ui.min_rect().left();
    rect = rect.translate(Vec2::new(motion::glide(ui.ctx(), key.with("place"), rect.left() - start) + start - rect.left(), 0.0));
    let fill = motion::tint(ui.ctx(), key.with("fill"), fill);
    let (shown, over) = (motion::fade(ui.ctx(), key.with("active"), active), motion::fade(ui.ctx(), key.with("over"), resp.contains_pointer()));
    if shown < 1.0 && over > 0.0 {
        ui.painter().rect_filled(rect, 18.0, p.tile.gamma_multiply(over));
    }
    if shown > 0.0 {
        ui.painter().rect_filled(rect.shrink2(Vec2::new((1.0 - shown) * 10.0, (1.0 - shown) * 4.0)), 18.0, fill.gamma_multiply(shown));
    }
    let inside = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let mark = Pos2::new(rect.left() + 24.0, rect.center().y);
    if tab.loading {
        spinner(&inside, mark, 6.5, color, motion::pulse(ui.ctx()));
    } else if marked {
        inside.text(mark, Align2::CENTER_CENTER, route_icon(route), icons(16.0), color);
    }
    let at = Pos2::new(rect.left() + left, rect.center().y - galley.size().y / 2.0);
    inside.galley(at, galley, color);

    let via = match route {
        Route::Direct => "direct connection",
        Route::Tor => "through Tor",
        Route::Vpn => "through your VPN’s proxy",
        Route::Mixnet => "through the mixnet",
        Route::Offline => "offline",
    };
    let name = format!("{}, {via}", tab.title);
    finish(ui, &resp, WidgetType::SelectableLabel, &name, &name, p, mem);
    if active && ui.memory(|m| m.data.get_temp::<u64>(Id::new("shown-tab")) != Some(tab.id)) {
        ui.memory_mut(|m| m.data.insert_temp(Id::new("shown-tab"), tab.id));
        resp.scroll_to_me(None);
    }
    if resp.clicked() && !active {
        out.push(format!("switch_tab:{}", tab.id));
    }
    let mut close = resp.middle_clicked();
    if closable && (active || resp.contains_pointer()) {
        let spot = Rect::from_center_size(Pos2::new(rect.right() - 18.0, rect.center().y), Vec2::splat(24.0));
        let cross = ui.interact(spot, resp.id.with("close"), Sense::click());
        if cross.hovered() {
            ui.painter().circle_filled(spot.center(), 12.0, color.gamma_multiply(0.2));
        }
        inside.text(spot.center(), Align2::CENTER_CENTER, icon::CLOSE, icons(13.0), color);
        finish(ui, &cross, WidgetType::Button, &format!("Close {}", tab.title), "Close tab (Ctrl+W)", p, mem);
        close |= cross.clicked();
    }
    if close {
        out.push(format!("close_tab:{}", tab.id));
    }
}

fn toolbar(ctx: &egui::Context, view: &ChromeView, p: &Palette, hint: Option<String>, mem: &mut Memory, out: &mut Vec<String>) {
    let frame = Frame::none().fill(p.page).inner_margin(Margin { left: SIDE - 6.0, right: SIDE, top: 0.0, bottom: 12.0 });
    egui::TopBottomPanel::top("toolbar").frame(frame).exact_height(56.0).show_separator_line(false).show(ctx, |ui| {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if icon_button(ui, view.can_back, icon::BACK, "Back", "Back (Alt+Left)", p, mem) {
                out.push("back".into());
            }
            if icon_button(ui, view.can_forward, icon::FORWARD, "Forward", "Forward (Alt+Right)", p, mem) {
                out.push("forward".into());
            }
            if view.tabs.get(view.active).is_some_and(|t| t.loading) {
                if icon_button(ui, true, icon::CLOSE, "Stop", "Stop loading", p, mem) {
                    out.push("stop".into());
                }
            } else if icon_button(ui, true, icon::RELOAD, "Reload", "Reload (Ctrl+R)", p, mem) {
                out.push("reload".into());
            }
            if icon_button(ui, true, icon::HOME, "Home", "Home", p, mem) {
                out.push("home".into());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let open = mem.panel == Some(Panel::Menu);
                if text_button(ui, "Menu", "Everything else in OpenSearch", open, p, mem) {
                    mem.panel = if open { None } else { Some(Panel::Menu) };
                }
                if text_button(ui, "Library", "Pages and files you can search offline", false, p, mem) {
                    out.push("open_index".into());
                }
                if view.website {
                    let open = mem.panel == Some(Panel::Page);
                    if text_button(ui, "This page", "Save, read or check this page", open, p, mem) {
                        mem.panel = if open { None } else { Some(Panel::Page) };
                    }
                }
                ui.add_space(4.0);
                address_bar(ui, view, p, hint, mem, out);
            });
        });
    });
}

fn address_bar(ui: &mut Ui, view: &ChromeView, p: &Palette, hint: Option<String>, mem: &mut Memory, out: &mut Vec<String>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width() - 8.0, 44.0), Sense::hover());
    let edit_id = Id::new("address");
    // Before the field reads what was typed, which can come in the same frame.
    if ui.ctx().input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::L)) {
        ui.memory_mut(|m| m.request_focus(edit_id));
        mem.editing = false;
    }
    begin_address(ui.ctx(), edit_id, &view.address, mem, out);
    let focused = ui.memory(|m| m.has_focus(edit_id));
    ui.painter().rect_filled(rect, 22.0, p.tile);
    let ring = motion::fade(ui.ctx(), edit_id.with("ring"), focused);
    if ring > 0.0 {
        ui.painter().rect_stroke(rect.expand((1.0 - ring) * 3.0), 22.0, Stroke::new(2.5 * ring, p.violet.gamma_multiply(ring)));
    }
    if let Some(tab) = view.tabs.get(view.active) {
        progress(ui, rect, tab, p);
    }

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
    let (fill, ink) = if route == Route::Direct { (p.ground, p.ink) } else { route_colors(route, p) };
    let key = Id::new("connection");
    let (fill, ink) = (motion::tint(ui.ctx(), key.with("fill"), fill), motion::tint(ui.ctx(), key.with("ink"), ink));
    let galley = ui.painter().layout_no_wrap(label.to_string(), semibold(13.5), ink);
    let width = motion::glide(ui.ctx(), key.with("width"), galley.size().x + 62.0);
    let button = Rect::from_min_size(rect.min + Vec2::splat(6.0), Vec2::new(width, 32.0));
    let resp = ui.interact(button, key, Sense::click());
    ui.painter().rect_filled(button, 16.0, fill);
    let over = motion::fade(ui.ctx(), key.with("over"), resp.hovered() || panel_open);
    ui.painter().rect_filled(button, 16.0, ink.gamma_multiply(0.1 * over));
    let middle = button.center().y;
    ui.painter().text(Pos2::new(button.left() + 20.0, middle), Align2::CENTER_CENTER, route_icon(route), icons(16.0), ink);
    ui.painter().galley(Pos2::new(button.left() + 33.0, middle - galley.size().y / 2.0), galley, ink);
    ui.painter().text(Pos2::new(button.right() - 17.0, middle), Align2::CENTER_CENTER, icon::DOWN, icons(12.0), ink);
    finish(ui, &resp, WidgetType::Button, &format!("Connection: {label}"), "Change the connection and what is blocked", p, mem);
    if resp.clicked() {
        mem.panel = if panel_open { None } else { Some(Panel::Connection) };
    }

    // What the pointer is on, or what the browser is doing, at the far end.
    let news = match view.tor_progress {
        _ if focused => String::new(),
        Some(done) => {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
            format!("Connecting to Tor, {:.0}%", done * 100.0)
        }
        None => hint.unwrap_or_else(|| view.status.clone()),
    };
    let mut end = rect.right() - 18.0;
    if !news.is_empty() {
        let mut job = LayoutJob::simple_singleline(news, medium(13.0), p.ink_2);
        job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - button.right()) * 0.55);
        let galley = ui.fonts(|f| f.layout_job(job));
        end -= galley.size().x;
        ui.painter().galley(Pos2::new(end, rect.center().y - galley.size().y / 2.0), galley, p.ink_2);
        end -= 16.0;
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
                job.append(part, 0.0, TextFormat::simple(medium(15.0), color));
            }
        }
        if text.is_empty() {
            job.append("", 0.0, TextFormat::simple(medium(15.0), p.ink));
        }
        ui.fonts(|f| f.layout_job(job))
    };
    let area = Rect::from_min_max(Pos2::new(button.right() + 12.0, rect.top()), Pos2::new(end, rect.bottom()));
    let edit = egui::TextEdit::singleline(&mut mem.address)
        .id(edit_id)
        .frame(false)
        .margin(Margin::ZERO)
        .desired_width(area.width())
        .vertical_align(Align::Center)
        .min_size(area.size())
        .hint_text(RichText::new("Search or enter an address").font(medium(15.0)).color(p.ink_2))
        .layouter(&mut layouter);
    let resp = ui.put(area, edit);
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::TextEdit, true, "Address and search"));

    // A click gives it the keyboard only now.
    begin_address(ui.ctx(), edit_id, &view.address, mem, out);
    if resp.lost_focus() {
        mem.editing = false;
        if ui.input(|i| i.key_pressed(Key::Enter)) && !mem.address.trim().is_empty() {
            out.push(format!("go:{}", mem.address.trim()));
        }
    }
}

/// Selects the whole address, ready to be replaced, once the field has got the keyboard.
fn begin_address(ctx: &egui::Context, edit_id: Id, address: &str, mem: &mut Memory, out: &mut Vec<String>) {
    if mem.editing || !ctx.memory(|m| m.has_focus(edit_id)) {
        return;
    }
    mem.editing = true;
    mem.address = address.to_string();
    out.push("focus_chrome".into());
    let mut state = egui::TextEdit::load_state(ctx, edit_id).unwrap_or_default();
    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(address.chars().count()));
    state.cursor.set_char_range(Some(all));
    state.store(ctx, edit_id);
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

/// A coloured tile above the page, with its choices as buttons.
fn message(ctx: &egui::Context, id: &str, text: &str, choices: &[(&str, &str)], fill: Color32, out: &mut Vec<String>) {
    let frame = Frame::none()
        .fill(fill)
        .rounding(26.0)
        .outer_margin(Margin { left: SIDE, right: SIDE, top: 0.0, bottom: 12.0 })
        .inner_margin(Margin { left: 24.0, right: 10.0, top: 9.0, bottom: 9.0 });
    let here = motion::enter(ctx, Id::new((id, "enter")), &text.to_string());
    egui::TopBottomPanel::top(id.to_string()).frame(frame).show_separator_line(false).show(ctx, |ui| {
        ui.set_opacity(here);
        // The bar is as high as its text, which gets the space the choices leave.
        let labels: Vec<_> = choices
            .iter()
            .enumerate()
            .map(|(i, (label, _))| {
                // The first choice stands out; the rest are plain.
                let (back, ink) = if i == 0 { (BLACK, Color32::WHITE) } else { (Color32::from_white_alpha(120), BLACK) };
                let galley = ui.painter().layout_no_wrap(label.to_string(), semibold(14.0), ink);
                (galley.size() + Vec2::new(32.0, 17.0), back, galley, ink)
            })
            .collect();
        let taken: f32 = labels.iter().map(|(size, ..)| size.x + ui.spacing().item_spacing.x).sum();
        let room = (ui.available_width() - taken - 8.0).max(120.0);
        let text = ui.painter().layout(text.to_string(), medium(14.5), BLACK, room);
        let height = labels.iter().map(|(size, ..)| size.y).fold(text.size().y, f32::max);
        let size = Vec2::new(ui.available_width(), height);
        ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
            for ((label, command), (size, back, galley, ink)) in choices.iter().zip(labels).rev() {
                let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                let over = motion::fade(ui.ctx(), resp.id.with("over"), resp.hovered());
                let back = back.gamma_multiply(1.0 - 0.15 * over);
                let pressed = pressed(ui, &resp) * 1.5;
                ui.painter().rect_filled(rect.shrink(pressed), rect.height() / 2.0, back);
                ui.painter().galley(rect.center() - galley.size() / 2.0, galley, ink);
                focus_ring(ui, &resp, rect.expand(3.0), &LIGHT);
                resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, *label));
                if resp.clicked() {
                    out.push(command.to_string());
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.label(text));
        });
    });
}

/// A tile on one side of the page, scrolling when the window is short.
fn side_panel(ctx: &egui::Context, right: bool, width: f32, p: &Palette, content: impl FnOnce(&mut Ui)) {
    // The page keeps its own space to the panel.
    let (before, after) = if right { (0.0, SIDE) } else { (SIDE, 0.0) };
    let around = Frame::none().fill(p.page).inner_margin(Margin { left: before, right: after, top: 2.0, bottom: SIDE });
    // The page gets its new size at once, and the panel then comes in from its own side.
    let here = motion::enter(ctx, Id::new("panel-enter"), &(right, width as u32));
    let away = (1.0 - here) * 28.0;
    let shift = if right { away } else { -away };
    let tile = Frame::none()
        .fill(p.tile)
        .rounding(26.0)
        .outer_margin(Margin { left: shift, right: -shift, top: 0.0, bottom: 0.0 })
        .inner_margin(Margin::symmetric(16.0, 10.0));
    let panel = if right { egui::SidePanel::right("right-panel") } else { egui::SidePanel::left("left-panel") };
    panel.frame(around).exact_width(width).resizable(false).show_separator_line(false).show(ctx, |ui| {
        ui.set_opacity(here);
        tile.show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.add_space(12.0);
                content(ui);
                ui.add_space(12.0);
            });
        });
    });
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
        ("Check", &[("What this site tried to collect", "report"), ("Open in a masked window", "masked_open")]),
    ];
    links(ctx, &groups, p, mem, out);
}

fn menu_panel(ctx: &egui::Context, p: &Palette, mem: &mut Memory, out: &mut Vec<String>) {
    let groups = crate::menu::GROUPS.each_ref().map(|group| {
        (group.title, group.places.iter().map(|place| (place.label, place.command)).collect::<Vec<_>>())
    });
    let groups: Vec<(&str, &[(&str, &str)])> = groups.iter().map(|(title, rows)| (*title, rows.as_slice())).collect();
    links(ctx, &groups, p, mem, out);
}

/// Grouped rows that each send a command and close the panel.
fn links(ctx: &egui::Context, groups: &[(&str, &[(&str, &str)])], p: &Palette, mem: &mut Memory, out: &mut Vec<String>) {
    side_panel(ctx, true, 300.0, p, |ui| {
        for (i, (title, rows)) in groups.iter().enumerate() {
            if i > 0 {
                ui.add_space(16.0);
            }
            heading(ui, title, p);
            for (label, command) in *rows {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
                let over = motion::fade(ui.ctx(), resp.id.with("over"), resp.hovered());
                ui.painter().rect_filled(rect, 17.0, p.ground.gamma_multiply(over));
                focus_ring(ui, &resp, rect, p);
                let at = rect.left_center() + Vec2::new(12.0 + 3.0 * over, 0.0);
                ui.painter().text(at, Align2::LEFT_CENTER, *label, medium(14.5), p.ink);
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
    side_panel(ctx, false, 348.0, p, |ui| {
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
                ("safer", "Safer", "Also hides your graphics card and sound system from sites."),
                ("safest", "Safest", "Also runs scripts a slower, safer way. Sites still work."),
                ("text", "Text only", "No scripts. Pages show as plain text, and many do not work."),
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
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(RichText::new(text).font(semibold(17.0)).color(p.ink));
    });
    ui.add_space(6.0);
}

#[derive(PartialEq)]
enum Kind {
    Radio,
    Check,
}

/// A choice with its effect written under it. The whole row can be clicked.
fn option(ui: &mut Ui, kind: Kind, on: bool, name: &str, effect: &str, p: &Palette) -> bool {
    let width = ui.available_width();
    let left = 44.0;
    let title = ui.painter().layout_no_wrap(name.to_string(), semibold(14.5), p.ink);
    let detail = (!effect.is_empty())
        .then(|| ui.painter().layout(effect.to_string(), medium(13.0), p.ink_2, width - left - 14.0));
    let height = title.size().y + detail.as_ref().map_or(0.0, |d| d.size().y + 2.0) + 18.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    ui.add_space(2.0);
    let painter = ui.painter();
    let back = motion::fade(ui.ctx(), resp.id.with("back"), (on && kind == Kind::Radio) || resp.hovered());
    painter.rect_filled(rect, 18.0, p.ground.gamma_multiply(back));
    let c = Pos2::new(rect.left() + 23.0, rect.top() + 9.0 + title.size().y / 2.0);
    let chosen = motion::fade(ui.ctx(), resp.id.with("chosen"), on);
    if chosen < 1.0 {
        let round = if kind == Kind::Radio { 9.5 } else { 6.0 };
        painter.rect_stroke(Rect::from_center_size(c, Vec2::splat(19.0)), round, Stroke::new(1.5_f32, p.line_strong));
    }
    if chosen > 0.0 {
        let size = 8.0 + 12.0 * chosen;
        let round = if kind == Kind::Radio { size / 2.0 } else { size * 0.3 };
        painter.rect_filled(Rect::from_center_size(c, Vec2::splat(size)), round, VIOLET.gamma_multiply(chosen));
        painter.text(c, Align2::CENTER_CENTER, icon::CHECK, icons(13.0), Color32::WHITE.gamma_multiply(chosen));
    }
    let at = rect.min + Vec2::new(left, 9.0);
    let below = title.size().y + 2.0;
    painter.galley(at, title, p.ink);
    if let Some(detail) = detail {
        painter.galley(at + Vec2::new(0.0, below), detail, p.ink_2);
    }
    focus_ring(ui, &resp, rect, p);
    let role = if kind == Kind::Radio { WidgetType::RadioButton } else { WidgetType::Checkbox };
    resp.widget_info(|| WidgetInfo::selected(role, true, on, format!("{name}. {effect}")));
    resp.clicked() && !(kind == Kind::Radio && on)
}

/// How far a button is pushed in, from 0 to 1.
fn pressed(ui: &Ui, resp: &Response) -> f32 {
    motion::fade(ui.ctx(), resp.id.with("down"), resp.is_pointer_button_down_on())
}

/// Part of a circle that goes round, or stands still when nothing should move.
fn spinner(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32, time: Option<f32>) {
    let from = time.unwrap_or(0.0) * 6.5;
    let points = (0..=20).map(|n| center + radius * Vec2::angled(from + n as f32 * 0.21)).collect();
    painter.add(egui::Shape::line(points, Stroke::new(2.0_f32, color)));
}

/// A line under the address that grows while a page loads. How much is left is not known, so it
/// slows down as it goes.
fn progress(ui: &Ui, bar: Rect, tab: &TabView, p: &Palette) {
    let id = Id::new(("progress", tab.id));
    let shown = motion::fade(ui.ctx(), id.with("shown"), tab.loading);
    if shown == 0.0 {
        ui.data_mut(|d| d.remove::<(f32, f64)>(id));
        return;
    }
    let target = if tab.loading {
        let _ = motion::pulse(ui.ctx());
        let waited = tab.asked.elapsed().as_secs_f32();
        let head = if tab.answered { 0.45 } else { 0.08 };
        head + (0.92 - head) * (1.0 - (-waited / 5.0).exp())
    } else {
        1.0
    };
    let track = Rect::from_min_max(Pos2::new(bar.left() + 22.0, bar.bottom() + 3.0), Pos2::new(bar.right() - 22.0, bar.bottom() + 6.0));
    let done = motion::glide_from(ui.ctx(), id, 0.0, target * track.width());
    let filled = Rect::from_min_size(track.min, Vec2::new(done, track.height()));
    ui.painter().rect_filled(filled, 1.5, p.violet.gamma_multiply(shown));
}

/// The start page's tiles, where `base.css` puts them, until the page itself is there. Gives where
/// the search field is.
pub fn start_page(ctx: &egui::Context, area: Rect) -> Rect {
    // Narrower pages arrange their tiles in another way.
    if area.width() < 810.0 {
        return Rect::NOTHING;
    }
    const GAP: f32 = 14.0;
    const PHOTO: Color32 = Color32::from_rgb(0x3d, 0x3f, 0x4a);
    let dark = ctx.theme() == Theme::Dark;
    let p = if dark { &DARK } else { &LIGHT };
    let painter = ctx.layer_painter(egui::LayerId::background()).with_clip_rect(area);
    let board = Rect::from_min_size(
        area.min + Vec2::new(GAP, 2.0),
        Vec2::new((area.width() - 2.0 * GAP).min(1650.0), (area.height() - 16.0).max(570.0)),
    );
    let board = board.translate(Vec2::new((area.width() - 2.0 * GAP - board.width()) / 2.0, 0.0));
    let (column, row) = ((board.width() + GAP) / 12.0, (board.height() + GAP) / 6.0);
    // Like `grid-area`: the lines a tile begins and ends at.
    let place = |top: f32, left: f32, bottom: f32, right: f32| {
        Rect::from_min_max(
            board.min + Vec2::new((left - 1.0) * column, (top - 1.0) * row),
            board.min + Vec2::new((right - 1.0) * column - GAP, (bottom - 1.0) * row - GAP),
        )
    };
    let find = place(1.0, 1.0, 3.0, 9.0);
    let vault = if dark { Color32::from_rgb(0x3a, 0x36, 0x48) } else { BLACK };
    for (tile, color) in [
        (find, p.tile),
        (place(1.0, 9.0, 4.0, 13.0), PHOTO),
        (place(3.0, 1.0, 7.0, 5.0), YELLOW),
        (place(3.0, 5.0, 5.0, 9.0), CORAL),
        (place(5.0, 5.0, 7.0, 7.0), vault),
        (place(5.0, 7.0, 7.0, 9.0), MINT),
        (place(4.0, 9.0, 7.0, 13.0), PHOTO),
    ] {
        painter.rect_filled(tile, 26.0, color);
    }
    let inside = find.shrink2(Vec2::new(26.0, 24.0));
    let size = (inside.height() - 153.0).clamp(19.05, 52.5);
    painter.text(inside.min, Align2::LEFT_TOP, "What are you looking for?", semibold(size), p.ink);
    let heading = size * 1.05;
    let quick = if inside.height() > 165.0 { 41.25 } else { 0.0 };
    let field = 71.25;
    let above = if quick > 0.0 { (inside.height() - heading - field - quick) / 2.0 } else { inside.height() - heading - field };
    let field = Rect::from_min_size(inside.min + Vec2::new(0.0, heading + above), Vec2::new(inside.width(), field));
    painter.rect_filled(field, field.height() / 2.0, p.ground);
    field
}

/// Fills the place of a website that has not answered yet.
pub fn opening(ctx: &egui::Context, area: Rect, host: &str, tor: bool, waited: f32) {
    let p = if ctx.theme() == Theme::Dark { &DARK } else { &LIGHT };
    // Most sites answer before this is worth looking at.
    let here = ((waited - 0.15) / 0.25).clamp(0.0, 1.0);
    let painter = ctx.layer_painter(egui::LayerId::background()).with_clip_rect(area);
    let time = motion::pulse(ctx);
    let middle = area.center() - Vec2::new(0.0, 24.0);
    for (n, color) in [p.ink, VIOLET, CORAL, YELLOW, MINT].into_iter().enumerate() {
        // Each tile hops a little after the one before it.
        let beat = time.map_or(0.0, |t| ((t * 5.2 - n as f32 * 0.55).sin()).max(0.0));
        let at = middle + Vec2::new((n as f32 - 2.0) * 30.0, -16.0 * beat);
        let size = Vec2::new(22.0 - 2.0 * beat, 22.0 + 2.0 * beat);
        painter.rect_filled(Rect::from_center_size(at, size), 7.0, color.gamma_multiply(here));
    }
    let text = match (waited > 9.0, tor) {
        (true, _) => format!("{host} is taking a while"),
        (false, true) => format!("Opening {host} through Tor"),
        (false, false) => format!("Opening {host}"),
    };
    let below = middle + Vec2::new(0.0, 44.0);
    painter.text(below, Align2::CENTER_CENTER, text, medium(15.0), p.ink_2.gamma_multiply(here));
    if time.is_none() {
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }
}

fn text_button(ui: &mut Ui, label: &str, hint: &str, active: bool, p: &Palette, mem: &mut Memory) -> bool {
    let key = Id::new(("button", label));
    let color = motion::tint(ui.ctx(), key.with("ink"), if active { p.tile } else { p.ink });
    let galley = ui.painter().layout_no_wrap(label.to_string(), medium(14.0), color);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 28.0, 40.0), Sense::click());
    let over = motion::fade(ui.ctx(), key.with("over"), active || resp.hovered());
    let fill = motion::tint(ui.ctx(), key.with("fill"), if active { p.ink } else { p.tile });
    let small = pressed(ui, &resp) * 2.0 + (1.0 - over) * 4.0;
    ui.painter().rect_filled(rect.shrink(small), 20.0, fill.gamma_multiply(over));
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
    finish(ui, &resp, WidgetType::Button, label, hint, p, mem);
    resp.clicked()
}

fn icon_button(ui: &mut Ui, enabled: bool, glyph: &str, name: &str, hint: &str, p: &Palette, mem: &mut Memory) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(36.0), sense);
    let key = Id::new(("button", name));
    let over = motion::fade(ui.ctx(), key.with("over"), enabled && resp.hovered());
    let down = pressed(ui, &resp);
    ui.painter().circle_filled(rect.center(), 14.0 + 4.0 * over - 2.0 * down, p.tile.gamma_multiply(over));
    let color = motion::tint(ui.ctx(), key.with("ink"), if enabled { p.ink } else { p.ink.gamma_multiply(0.35) });
    // Arrows lean the way they go, and the reload arrow turns when it is used.
    let lean = match glyph {
        icon::BACK => -2.0,
        icon::FORWARD => 2.0,
        _ => 0.0,
    };
    let turns = ui.data_mut(|d| {
        let turns = d.get_temp_mut_or_default::<f32>(key.with("turns"));
        if glyph == icon::RELOAD && resp.clicked() {
            *turns += 360.0;
        }
        *turns
    });
    let angle = (motion::glide(ui.ctx(), key.with("angle"), turns) % 360.0).to_radians();
    let galley = ui.painter().layout_no_wrap(glyph.to_string(), icons(18.0), color);
    let turn = egui::emath::Rot2::from_angle(angle);
    let at = rect.center() + Vec2::new(lean * down, 0.0) - turn * (galley.size() / 2.0);
    ui.painter().add(egui::epaint::TextShape::new(at, galley, color).with_angle(angle));
    finish(ui, &resp, WidgetType::Button, name, hint, p, mem);
    enabled && resp.clicked()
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

    /// What the address bar asks for when all of these events come at `frames`, then Enter.
    fn typed(address: &str, before: impl Fn(&egui::Context), frames: Vec<Vec<egui::Event>>) -> Vec<String> {
        let ctx = egui::Context::default();
        install(&ctx);
        let view = ChromeView { address: address.to_string(), ..Default::default() };
        let mut said = Vec::new();
        let mut frame = |events: Vec<egui::Event>| {
            let size = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0));
            let _ = ctx.run(egui::RawInput { screen_rect: Some(size), events, ..Default::default() }, |ctx| {
                said.extend(draw(ctx, &view));
            });
        };
        frame(vec![]);
        before(&ctx);
        frames.into_iter().for_each(&mut frame);
        frame(vec![press(Key::Enter, Modifiers::NONE)]);
        said.retain(|s| s != "focus_chrome");
        said
    }

    fn press(key: Key, modifiers: Modifiers) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn letters(text: &str) -> impl Iterator<Item = egui::Event> + '_ {
        text.chars().map(|c| egui::Event::Text(c.to_string()))
    }

    #[test]
    fn nothing_typed_after_ctrl_l_is_lost() {
        let open = || press(Key::L, Modifiers::COMMAND);
        for old in ["", "https://old.example/"] {
            for size in [1, 3, 11] {
                let mut frames: Vec<Vec<_>> = letters("example.com").collect::<Vec<_>>().chunks(size).map(<[_]>::to_vec).collect();
                assert_eq!(typed(old, |_| (), [vec![vec![open()]], frames.clone()].concat()), ["go:example.com"]);
                // A busy window gets everything at once.
                frames[0].insert(0, open());
                assert_eq!(typed(old, |_| (), frames), ["go:example.com"]);
            }
        }
    }

    #[test]
    fn the_address_bar_can_be_given_the_keyboard() {
        let give = |ctx: &egui::Context| ctx.memory_mut(|m| m.request_focus(Id::new("address")));
        let frames = letters("example.com").map(|letter| vec![letter]).collect();
        assert_eq!(typed("https://old.example/", give, frames), ["go:example.com"]);
    }
}
