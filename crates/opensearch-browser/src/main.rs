use std::sync::{Arc, RwLock};

use opensearch_browser::OpenSearchApp;
use opensearch_index::InvertedIndex;

fn main() -> eframe::Result<()> {
    opensearch_vault::harden_process_memory();

    // Enforce strict WebView2 privacy & DNS-leak-prevention flags before any WebView initializes:
    // - Disable non-proxied WebRTC UDP (prevents local/public IP leak)
    // - Disable background networking, pings, sync, domain reliability, component updates
    // - Force all DNS resolution through our Rust SOCKS5 proxies (DoH / Tor arti)
    std::env::set_var(
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "--webrtc-ip-handling-policy=disable_non_proxied_udp \
         --enforce-webrtc-ip-permission-check \
         --disable-background-networking \
         --no-pings \
         --disable-domain-reliability \
         --disable-sync \
         --disable-component-update \
         --host-resolver-rules=\"MAP * ~NOTFOUND , EXCLUDE 127.0.0.1\"",
    );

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
