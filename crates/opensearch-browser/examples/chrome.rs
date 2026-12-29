//! Shows the window without pages or a network, to work on how it looks:
//! `cargo run -p opensearch-browser --example chrome -- [tor|offline|error|many] [dark]`
//! Commands are printed instead of being carried out.

use eframe::egui;
use opensearch_browser::chrome_ui::{draw, install, ChromeView, TabView};

struct Demo(ChromeView);

impl eframe::App for Demo {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        for command in draw(ctx, &self.0) {
            println!("{command}");
        }
        egui::CentralPanel::default().show(ctx, |_| {});
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| args.iter().any(|a| a == name);
    let tab = |id, title: &str, tor| TabView { id, title: title.into(), tor, loading: false };
    let mut tabs = vec![
        tab(1, "Tide table", false),
        tab(2, "harbour-interviews.md", false),
        tab(3, "New tab", true),
    ];
    if has("many") {
        tabs.extend((4..24).map(|n| tab(n, "How to read a tide table: a guide", n % 5 == 0)));
    }
    let view = ChromeView {
        active: if has("tor") { 2 } else { 0 },
        tabs,
        can_back: true,
        can_forward: false,
        address: if has("tor") { String::new() } else { "https://en.wikipedia.org/wiki/Tide_table".into() },
        offline: has("offline"),
        tor_progress: has("tor").then_some(0.4),
        security: "safer".into(),
        letterbox: true,
        web_search: true,
        tor_for_new_tabs: false,
        saved: 1204,
        error: has("error").then(|| "example.org did not answer. Check the address, or try again.".into()),
        status: String::new(),
    };
    let dark = has("dark");
    eframe::run_native(
        "OpenSearch",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 820.0]),
            ..Default::default()
        },
        Box::new(move |cc| {
            install(&cc.egui_ctx);
            cc.egui_ctx.set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
            Ok(Box::new(Demo(view)))
        }),
    )
}
