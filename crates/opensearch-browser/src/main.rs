use std::sync::{Arc, RwLock};

use opensearch_browser::OpenSearchApp;
use opensearch_index::InvertedIndex;

fn main() -> eframe::Result<()> {
    opensearch_vault::harden_process_memory();

    let index = Arc::new(RwLock::new(InvertedIndex::new()));
    let native_options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_title("OpenSearch — Encrypted Local Search & Browser"),
        ..Default::default()
    };

    eframe::run_native(
        "OpenSearch",
        native_options,
        Box::new(|_cc| Ok(Box::new(OpenSearchApp::new(index)))),
    )
}
