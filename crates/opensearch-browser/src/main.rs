// No console window behind the browser.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use opensearch_browser::OpenSearchApp;

fn main() -> eframe::Result<()> {
    opensearch_browser::begin();
    opensearch_vault::harden_process_memory();

    #[cfg(target_os = "linux")]
    gtk::init().expect("GTK is needed to show pages");

    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([720.0, 480.0])
            // The window draws its own buttons beside the tabs.
            .with_decorations(false)
            .with_icon(eframe::egui::IconData {
                // assets/opensearch-logo.png at 64 by 64, as plain pixels.
                rgba: include_bytes!("../assets/icon-64.rgba").to_vec(),
                width: 64,
                height: 64,
            })
            .with_title("OpenSearch"),
        ..Default::default()
    };

    // Made before the window, so that what is slow to start does so while the window is made.
    let app = if std::env::var_os("OPENSEARCH_OLD_START").is_none() { Some(OpenSearchApp::new()) } else { None };
    let ended = eframe::run_native(
        "OpenSearch",
        native_options,
        Box::new(|window| {
            let app = app.unwrap_or_else(OpenSearchApp::new);
            app.dress(&window.egui_ctx);
            Ok(Box::new(app))
        }),
    );
    // There is no console to print to, and closing without a word looks like nothing happened.
    #[cfg(windows)]
    if let Err(e) = &ended {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("OpenSearch could not start")
            .set_description(format!("Updating your graphics driver may help.\n\n{e}"))
            .show();
    }
    ended
}
