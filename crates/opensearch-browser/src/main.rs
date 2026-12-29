// No console window behind the browser.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use opensearch_browser::OpenSearchApp;

fn main() -> eframe::Result<()> {
    opensearch_vault::harden_process_memory();

    #[cfg(target_os = "linux")]
    gtk::init().expect("GTK is needed to show pages");

    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_title("OpenSearch"),
        ..Default::default()
    };

    eframe::run_native(
        "OpenSearch",
        native_options,
        Box::new(|_cc| Ok(Box::new(OpenSearchApp::new()))),
    )
}
