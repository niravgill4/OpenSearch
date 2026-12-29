//! Window chrome: theme, icons, tab strip, toolbar, panels, status bar and the page viewport.
//! State and behaviour live in `app.rs`.

use std::sync::atomic::Ordering;

use eframe::egui::{self, Color32, Margin, Pos2, RichText, Rounding, Sense, Stroke, Vec2};
use opensearch_ipc::TabRoutingMode;
use opensearch_net::{SecurityLevel, TorStatus};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::Rect;

pub use crate::app::{letterbox_bounds, OpenSearchApp};
use crate::ipc_guard::seal_page;
use crate::search_page::{
    render_home_html, render_index_html, render_local_file_html, render_serp_html,
    render_vault_html, render_welcome_html,
};

// Warm Neutral Obsidian Palette (Linear / Raycast / Apple Dark Mode)
const BG_TABSTRIP: Color32 = Color32::from_rgb(20, 20, 22);     // #141416 base
const BG_TOOLBAR: Color32 = Color32::from_rgb(28, 28, 31);      // #1C1C1F elevated
const BG_OMNIBOX: Color32 = Color32::from_rgb(16, 16, 18);      // #101012 recessed pill
const BG_HOVER: Color32 = Color32::from_rgb(38, 38, 42);        // #26262A hover
const HAIRLINE: Color32 = Color32::from_rgb(44, 44, 49);        // #2C2C31 1px border
const TEXT_PRIMARY: Color32 = Color32::from_rgb(244, 244, 245); // #F4F4F5
const TEXT_MUTED: Color32 = Color32::from_rgb(161, 161, 170);   // #A1A1AA
const GOOGLE_BLUE: Color32 = Color32::from_rgb(96, 165, 250);   // #60A5FA quiet blue
const GOOGLE_GREEN: Color32 = Color32::from_rgb(52, 211, 153);  // #34D399 emerald verified
const TOR_AMBER: Color32 = Color32::from_rgb(251, 191, 36);     // #FBBF24 tor amber
const ERROR_RED: Color32 = Color32::from_rgb(251, 113, 133);    // #FB7185 rose alert

pub(crate) fn apply_chrome_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(7.0, 6.0);
    style.spacing.button_padding = Vec2::new(11.0, 5.5);
    style.spacing.window_margin = Margin::same(10.0);

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_TABSTRIP;
    visuals.window_fill = BG_TOOLBAR;
    visuals.extreme_bg_color = BG_OMNIBOX;
    visuals.faint_bg_color = BG_TOOLBAR;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.selection.bg_fill = GOOGLE_BLUE.linear_multiply(0.24);
    visuals.selection.stroke = Stroke::new(1.0_f32, GOOGLE_BLUE);

    visuals.widgets.noninteractive.bg_fill = BG_TOOLBAR;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, HAIRLINE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_MUTED);
    visuals.widgets.noninteractive.rounding = Rounding::same(8.0);

    visuals.widgets.inactive.bg_fill = Color32::from_rgb(20, 23, 31);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(20, 23, 31);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, HAIRLINE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.rounding = Rounding::same(8.0);

    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(52, 58, 74));
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.rounding = Rounding::same(8.0);

    visuals.widgets.active.bg_fill = BG_HOVER;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, GOOGLE_BLUE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.active.rounding = Rounding::same(8.0);

    style.visuals = visuals;
    ctx.set_style(style);
}

// Vector Icon Helpers
fn icon_button(
    ui: &mut egui::Ui,
    enabled: bool,
    tooltip: &str,
    draw_fn: impl FnOnce(&egui::Painter, Pos2, Color32),
) -> bool {
    let size = Vec2::new(28.0, 28.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        if enabled && resp.hovered() {
            ui.painter().circle_filled(rect.center(), 14.0, BG_HOVER);
        }
        let col = if !enabled {
            Color32::from_rgb(95, 99, 104)
        } else if resp.hovered() {
            TEXT_PRIMARY
        } else {
            TEXT_MUTED
        };
        draw_fn(ui.painter(), rect.center(), col);
    }
    resp.on_hover_text(tooltip).clicked() && enabled
}

fn draw_arrow_left(p: &egui::Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.7_f32, col);
    p.line_segment([c + Vec2::new(-5.5, 0.0), c + Vec2::new(5.5, 0.0)], s);
    p.line_segment([c + Vec2::new(-5.5, 0.0), c + Vec2::new(-0.5, -5.0)], s);
    p.line_segment([c + Vec2::new(-5.5, 0.0), c + Vec2::new(-0.5, 5.0)], s);
}

fn draw_arrow_right(p: &egui::Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.7_f32, col);
    p.line_segment([c + Vec2::new(-5.5, 0.0), c + Vec2::new(5.5, 0.0)], s);
    p.line_segment([c + Vec2::new(5.5, 0.0), c + Vec2::new(0.5, -5.0)], s);
    p.line_segment([c + Vec2::new(5.5, 0.0), c + Vec2::new(0.5, 5.0)], s);
}

fn draw_reload(p: &egui::Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.7_f32, col);
    let r = 5.5_f32;
    let pts: Vec<Pos2> = (0..=18)
        .map(|i| {
            let a = -0.3 + (i as f32 / 18.0) * std::f32::consts::PI * 1.55;
            Pos2::new(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect();
    p.add(egui::Shape::line(pts, s));
    let tip = Pos2::new(c.x + r * (-0.3_f32).cos(), c.y + r * (-0.3_f32).sin());
    p.line_segment([tip, tip + Vec2::new(-4.0, -0.8)], s);
    p.line_segment([tip, tip + Vec2::new(-0.2, -4.0)], s);
}

fn draw_home(p: &egui::Painter, c: Pos2, col: Color32) {
    let s = Stroke::new(1.6_f32, col);
    p.line_segment([c + Vec2::new(-6.0, 0.0), c + Vec2::new(0.0, -5.5)], s);
    p.line_segment([c + Vec2::new(0.0, -5.5), c + Vec2::new(6.0, 0.0)], s);
    p.line_segment([c + Vec2::new(-4.2, -1.5), c + Vec2::new(-4.2, 5.5)], s);
    p.line_segment([c + Vec2::new(4.2, -1.5), c + Vec2::new(4.2, 5.5)], s);
    p.line_segment([c + Vec2::new(-4.2, 5.5), c + Vec2::new(4.2, 5.5)], s);
}

impl eframe::App for OpenSearchApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if !self.theme_applied {
            apply_chrome_theme(ctx);
            self.theme_applied = true;
        }

        self.process_ipc_messages();
        self.process_bg_search(ctx);
        self.process_bg_images(ctx);

        // Row 1: Chrome-style Tab Strip
        egui::TopBottomPanel::top("tab_strip")
            .frame(
                egui::Frame::none()
                    .fill(BG_TABSTRIP)
                    .inner_margin(Margin::symmetric(10.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let mut switch_to = None;
                    let mut close_id = None;
                    for (i, tab) in self.broker.tabs.iter().enumerate() {
                        let selected = i == self.broker.active_tab;
                        let fill = if selected { BG_TOOLBAR } else { Color32::TRANSPARENT };
                        let dot_col = match tab.routing {
                            TabRoutingMode::DirectShielded => GOOGLE_GREEN,
                            TabRoutingMode::TorIsolated => TOR_AMBER,
                        };
                        let label_color = if selected { TEXT_PRIMARY } else { TEXT_MUTED };

                        let stroke = if selected {
                            Stroke::new(1.0_f32, HAIRLINE)
                        } else {
                            Stroke::NONE
                        };
                        egui::Frame::none()
                            .fill(fill)
                            .stroke(stroke)
                            .rounding(Rounding::same(8.0))
                            .inner_margin(Margin::symmetric(10.0, 5.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    let (drect, _) =
                                        ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                    ui.painter().circle_filled(drect.center(), 3.2, dot_col);
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new(&tab.title)
                                                    .size(12.5)
                                                    .color(label_color),
                                            )
                                            .frame(false),
                                        )
                                        .clicked()
                                    {
                                        switch_to = Some(i);
                                    }
                                    if self.broker.tabs.len() > 1
                                        && ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("\u{00D7}")
                                                        .size(13.0)
                                                        .color(TEXT_MUTED),
                                                )
                                                .frame(false),
                                            )
                                            .clicked()
                                    {
                                        close_id = Some(tab.id);
                                    }
                                });
                            });
                    }
                    if let Some(i) = switch_to {
                        self.broker.active_tab = i;
                        let url = self.broker.tabs[i].url.clone();
                        self.restore_url(&url);
                    }
                    if let Some(id) = close_id {
                        self.tab_webviews.remove(&id);
                        self.broker.close_tab(id);
                        self.bump_rev();
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("+").size(16.0).color(TEXT_MUTED))
                                .frame(false),
                        )
                        .on_hover_text("New Tab")
                        .clicked()
                    {
                        let mode = if self.tor_default {
                            if let Some(ref tor) = self.tor_proxy {
                                tor.trigger_bootstrap();
                            }
                            TabRoutingMode::TorIsolated
                        } else {
                            TabRoutingMode::DirectShielded
                        };
                        self.broker.open_tab(mode, self.tor_default);
                        self.go_home();
                    }
                    if ui
                        .add(
                            egui::Button::new(RichText::new("+ Tor").size(12.0).color(TOR_AMBER))
                                .frame(false),
                        )
                        .on_hover_text("New Tor-Isolated Tab (arti)")
                        .clicked()
                    {
                        if let Some(ref tor) = self.tor_proxy {
                            tor.trigger_bootstrap();
                        }
                        self.broker.open_tab(TabRoutingMode::TorIsolated, true);
                        self.go_home();
                    }
                });
            });

        // Row 2: Vector Navigation Icons + Pill Omnibox + Security Level / Letterbox / Offline / Index / Vault
        egui::TopBottomPanel::top("nav_toolbar")
            .frame(
                egui::Frame::none()
                    .fill(BG_TOOLBAR)
                    .inner_margin(Margin::symmetric(10.0, 6.0))
                    .stroke(Stroke::new(1.0_f32, HAIRLINE)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let active_tab_id = self.broker.tabs[self.broker.active_tab].id;
                    let can_back = self.broker.tabs[self.broker.active_tab].history_pos > 0;
                    let can_fwd = self.broker.tabs[self.broker.active_tab].history_pos + 1
                        < self.broker.tabs[self.broker.active_tab].history.len();

                    if icon_button(ui, can_back, "Back", draw_arrow_left) {
                        self.navigate_back();
                    }
                    if icon_button(ui, can_fwd, "Forward", draw_arrow_right) {
                        self.navigate_forward();
                    }
                    if icon_button(ui, true, "Reload", draw_reload) {
                        if let Some(twv) = self.tab_webviews.get(&active_tab_id) {
                            let _ = twv.webview.evaluate_script("location.reload()");
                        }
                    }
                    if icon_button(ui, true, "Home", draw_home) {
                        self.go_home();
                    }

                    let om_width = (ui.available_width() - 375.0).max(160.0);
                    let active_routing = self.broker.tabs[self.broker.active_tab].routing;
                    egui::Frame::none()
                        .fill(BG_OMNIBOX)
                        .stroke(Stroke::new(1.0_f32, HAIRLINE))
                        .rounding(Rounding::same(10.0))
                        .inner_margin(Margin::symmetric(12.0, 4.0))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (badge, col) = if self.is_offline_locked() {
                                    ("Offline", TOR_AMBER)
                                } else {
                                    match active_routing {
                                        TabRoutingMode::DirectShielded => ("Shielded", GOOGLE_GREEN),
                                        TabRoutingMode::TorIsolated => ("Tor", TOR_AMBER),
                                    }
                                };
                                ui.label(RichText::new(badge).size(11.5).color(col));
                                let resp = ui.add_sized(
                                    [(om_width - 75.0).max(90.0), 22.0],
                                    egui::TextEdit::singleline(&mut self.omnibox)
                                        .frame(false)
                                        .hint_text("Search locally, search the web, or enter URL"),
                                );
                                if resp.clicked() || resp.gained_focus() {
                                    if let Some(twv) = self.tab_webviews.get(&active_tab_id) {
                                        let _ = twv.webview.focus_parent();
                                    }
                                    resp.request_focus();
                                }
                                if resp.lost_focus()
                                    && ui.input(|i| i.key_pressed(egui::Key::Enter))
                                {
                                    let q = self.omnibox.clone();
                                    self.submit_input(&q);
                                }
                            });
                        });

                    // Security Level Slider (Standard -> Safer -> Safest)
                    let sec_col = match self.security_level {
                        SecurityLevel::Standard => TEXT_MUTED,
                        SecurityLevel::Safer => GOOGLE_GREEN,
                        SecurityLevel::Safest => TOR_AMBER,
                    };
                    if ui
                        .button(
                            RichText::new(format!("Sec: {}", self.security_level.label()))
                                .size(12.0)
                                .color(sec_col),
                        )
                        .on_hover_text("Cycle Security Level: Standard -> Safer (no WebGL/Audio) -> Safest (scriptless HTML)")
                        .clicked()
                    {
                        self.security_level = match self.security_level {
                            SecurityLevel::Standard => SecurityLevel::Safer,
                            SecurityLevel::Safer => SecurityLevel::Safest,
                            SecurityLevel::Safest => SecurityLevel::Standard,
                        };
                        self.bump_rev();
                    }

                    let priv_col = if self.is_offline_locked() || self.tor_default {
                        TOR_AMBER
                    } else if self.show_privacy_panel {
                        GOOGLE_BLUE
                    } else {
                        TEXT_PRIMARY
                    };
                    if ui
                        .button(RichText::new("Privacy").size(12.0).color(priv_col))
                        .on_hover_text("Tor Default, Letterboxing (200x100), and Offline Lock controls")
                        .clicked()
                    {
                        self.show_privacy_panel = !self.show_privacy_panel;
                        self.show_index_panel = false;
                        self.show_vault_panel = false;
                    }

                    if ui
                        .button(RichText::new("Index").size(12.0).color(TEXT_PRIMARY))
                        .on_hover_text("Open Local & Web Index Library")
                        .clicked()
                    {
                        self.show_privacy_panel = false;
                        self.go_index();
                    }

                    let vault_lbl = if self.vault_unlocked {
                        RichText::new("Vault").size(12.0).color(GOOGLE_GREEN)
                    } else {
                        RichText::new("Vault").size(12.0).color(TEXT_PRIMARY)
                    };
                    if ui
                        .button(vault_lbl)
                        .on_hover_text("Open OS-Cascade Encrypted Vault")
                        .clicked()
                    {
                        self.show_privacy_panel = false;
                        self.go_vault();
                    }

                    if ui
                        .button(RichText::new("Guide").size(12.0).color(TEXT_MUTED))
                        .on_hover_text("Open the OpenSearch Beta Tour & Plain-English Guide")
                        .clicked()
                    {
                        self.go_welcome();
                    }
                });

                if self.show_privacy_panel {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let lb_col = if self.letterbox_enabled { GOOGLE_GREEN } else { TEXT_MUTED };
                        if ui
                            .button(RichText::new(if self.letterbox_enabled { "Letterbox: ON" } else { "Letterbox: OFF" }).size(12.0).color(lb_col))
                            .on_hover_text("Snap external web viewports to 200x100px buckets to hide screen size")
                            .clicked()
                        {
                            self.letterbox_enabled = !self.letterbox_enabled;
                        }

                        let td_col = if self.tor_default { TOR_AMBER } else { TEXT_MUTED };
                        if ui
                            .button(RichText::new(if self.tor_default { "Tor Default: ON" } else { "Tor Default: OFF" }).size(12.0).color(td_col))
                            .on_hover_text("Route all new tabs through embedded Tor (arti) automatically")
                            .clicked()
                        {
                            self.tor_default = !self.tor_default;
                            if self.tor_default {
                                if let Some(ref tor) = self.tor_proxy {
                                    tor.trigger_bootstrap();
                                }
                            }
                        }

                        let locked = self.is_offline_locked();
                        if ui
                            .button(RichText::new(if locked { "Offline Lock: ON" } else { "Offline Lock: OFF" }).size(12.0).color(if locked { TOR_AMBER } else { TEXT_MUTED }))
                            .on_hover_text("Cut all external network connections completely")
                            .clicked()
                        {
                            self.offline_lock.store(!locked, Ordering::Relaxed);
                            self.bump_rev();
                        }

                        ui.checkbox(&mut self.web_fallback_enabled, "Live Web Search");
                    });
                }

                if self.show_index_panel {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Crawl URL:").color(TEXT_MUTED));
                        ui.add_sized(
                            [260.0, 24.0],
                            egui::TextEdit::singleline(&mut self.crawl_url_input),
                        );
                        if ui.button("Crawl Site").clicked() {
                            let u = self.crawl_url_input.clone();
                            self.crawl_seed_url(&u);
                        }
                        ui.separator();
                        ui.label(RichText::new("Folder:").color(TEXT_MUTED));
                        ui.add_sized(
                            [220.0, 24.0],
                            egui::TextEdit::singleline(&mut self.folder_input),
                        );
                        if ui.button("Index Folder").clicked() {
                            let p = self.folder_input.clone();
                            self.index_folder(&p);
                        }
                    });
                }

                if !self.show_vault_panel {
                    self.wipe_armed = false;
                }
                if self.show_vault_panel {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("DPAPI + Vault Passphrase:").color(TEXT_MUTED));
                        ui.add_sized(
                            [220.0, 24.0],
                            egui::TextEdit::singleline(&mut self.vault_passphrase).password(true),
                        );
                        let action_lbl = if self.vault_path.exists() {
                            "Unlock & Load"
                        } else {
                            "Create Vault"
                        };
                        if ui.button(action_lbl).clicked() {
                            self.unlock_or_create_vault();
                        }
                        if self.vault_unlocked && ui.button("Save Index").clicked() {
                            self.save_index_to_vault();
                        }
                        let wipe_label = if self.wipe_armed {
                            "Click again to destroy everything"
                        } else {
                            "Panic Wipe"
                        };
                        if ui
                            .add(egui::Button::new(RichText::new(wipe_label).color(ERROR_RED)))
                            .clicked()
                        {
                            if std::mem::replace(&mut self.wipe_armed, true) {
                                self.wipe_armed = false;
                                self.panic_wipe_all();
                            }
                        }
                    });
                }

                if let Some(err_msg) = self.ui_error.clone() {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&err_msg).color(ERROR_RED));
                        if ui.button("Dismiss").clicked() {
                            self.ui_error = None;
                        }
                    });
                }
            });

        // Footer Status Bar
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::none()
                    .fill(BG_TABSTRIP)
                    .inner_margin(Margin::symmetric(14.0, 5.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let tor_note = match self.tor_proxy.as_ref().map(|t| t.status()) {
                        Some(TorStatus::Ready) => "Tor: Connected".to_string(),
                        Some(TorStatus::Bootstrapping(f)) => {
                            ctx.request_repaint_after(std::time::Duration::from_millis(250));
                            format!("Tor: Bootstrapping {:.0}%", f * 100.0)
                        }
                        Some(TorStatus::Error(e)) => format!("Tor Error: {e}"),
                        Some(TorStatus::Idle) => "Tor: Standby".to_string(),
                        None => "Tor: Unavailable".to_string(),
                    };
                    let hw_note = if self.device_secret.is_some() {
                        "DPAPI Sealed"
                    } else {
                        "Passphrase Only"
                    };
                    let doc_count = self.broker.index.read().unwrap().docs.len();
                    ui.label(
                        RichText::new(format!(
                            "{}  |  {tor_note}  |  {hw_note}  |  {} tabs isolated",
                            self.status_line,
                            self.broker.tabs.len()
                        ))
                        .size(11.5)
                        .color(TEXT_MUTED),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !self.is_offline_locked() {
                            ui.checkbox(&mut self.web_fallback_enabled, "Live Web Search");
                        } else {
                            ui.label(
                                RichText::new("0 External Network")
                                    .size(11.5)
                                    .color(TOR_AMBER),
                            );
                        }
                        ui.label(
                            RichText::new(format!("{doc_count} local docs cached"))
                                .size(11.5)
                                .color(TEXT_MUTED),
                        );
                    });
                });
            });

        // Main Viewport: Per-Tab Isolated WebView2 with Optional 200x100px Letterboxing
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG_TABSTRIP))
            .show(ctx, |_ui| {
                let avail = ctx.available_rect();
                let active_tab = &self.broker.tabs[self.broker.active_tab];
                let active_tab_id = active_tab.id;
                let active_routing = active_tab.routing;
                let active_url = active_tab.url.clone();
                let is_external_http =
                    active_url.starts_with("http://") || active_url.starts_with("https://");

                let (bx, by, bw, bh) = letterbox_bounds(
                    avail.min.x,
                    avail.min.y,
                    avail.width(),
                    avail.height(),
                    self.letterbox_enabled && is_external_http,
                );
                let bounds = Rect {
                    position: LogicalPosition::new(bx, by).into(),
                    size: LogicalSize::new(bw, bh).into(),
                };

                self.ensure_tab_webview(ctx, frame, active_tab_id, active_routing, bounds);

                let offline_locked = self.is_offline_locked();
                let state_key = format!(
                    "rev:{}:{}:{}:{}:{}",
                    self.render_rev,
                    self.security_level.label(),
                    offline_locked,
                    active_tab_id,
                    active_url
                );

                // Hide all inactive tab WebViews
                for (&tid, twv) in self.tab_webviews.iter() {
                    if tid != active_tab_id {
                        let _ = twv.webview.set_visible(false);
                    }
                }

                let home_or_serp_html = if active_url == "opensearch://welcome" {
                    Some(render_welcome_html(
                        self.tor_default,
                        self.security_level.label(),
                        offline_locked,
                    ))
                } else if active_url == "opensearch://vault" {
                    let count = self.broker.index.read().unwrap().docs.len();
                    Some(render_vault_html(
                        self.vault_path.exists(),
                        self.vault_unlocked,
                        self.device_secret.is_some(),
                        count,
                        self.panel_notice.as_deref(),
                    ))
                } else if active_url == "opensearch://index" {
                    let count = self.broker.index.read().unwrap().docs.len();
                    Some(render_index_html(
                        count,
                        &self.crawl_url_input,
                        &self.folder_input,
                        self.panel_notice.as_deref(),
                    ))
                } else if active_url == "opensearch://home" {
                    let idx = self.broker.index.read().unwrap();
                    let count = idx.docs.len();
                    let terms = idx.autocomplete("", 60);
                    Some(render_home_html(count, &terms, offline_locked))
                } else if let Some(q) = active_url.strip_prefix("opensearch://search?q=") {
                    let count = self.broker.index.read().unwrap().docs.len();
                    self.last_serp.as_ref().map(|serp| {
                        render_serp_html(
                            q,
                            serp,
                            &self.last_images,
                            self.last_overview.as_ref(),
                            &self.serp_tab,
                            count,
                            self.ddg_next_form.is_some(),
                            self.serp_page,
                        )
                    })
                } else if let Some(file_path) = active_url.strip_prefix("file://") {
                    let content = std::fs::read_to_string(file_path)
                        .unwrap_or_else(|e| format!("Could not read file: {e}"));
                    Some(render_local_file_html(&active_url, &content))
                } else if self.security_level == SecurityLevel::Safest && is_external_http {
                    self.safest_html_cache.get(&active_url).cloned()
                } else {
                    None
                };

                if let Some(twv) = self.tab_webviews.get_mut(&active_tab_id) {
                    let _ = twv.webview.set_bounds(bounds);
                    let _ = twv.webview.set_visible(true);

                    if twv.rendered_state_key != state_key {
                        if let Some(html) = home_or_serp_html {
                            let _ = twv.webview.load_html(&seal_page(&html, &self.ipc_token));
                        } else {
                            let _ = twv.webview.load_url(&active_url);
                        }
                        twv.rendered_state_key = state_key;
                    }
                }
            });
    }
}
