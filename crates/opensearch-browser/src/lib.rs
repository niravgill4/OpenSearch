pub mod app;
#[cfg(test)]
mod app_tests;
pub mod broker;
pub mod chrome;
pub mod chrome_ui;
mod features;
mod filters;
pub mod ipc_guard;
mod library;
pub mod menu;
mod motion;
pub mod pages;
mod paths;
mod private_data;
pub mod renderer;
pub mod sandbox;
mod saving;
mod search;
pub mod search_page;
mod settings;
mod tabs;
mod web_results;
pub mod webview_args;
#[cfg(windows)]
mod webview_windows;
#[cfg(windows)]
mod windows_connections;
#[cfg(windows)]
mod windows_hello;
#[cfg(windows)]
mod windows_speech;
mod webviews;

pub use app::OpenSearchApp;
pub use broker::{BrowserBroker, BrowserTab};
pub use renderer::{RenderNode, RenderTree};
pub use sandbox::{JobSandbox, SandboxConfig, SandboxError};

/// Writes how long something took since `began`, for the check in `.github/try-it.ps1`.
pub(crate) fn timing(what: &str, began: std::time::Instant) {
    if cfg!(debug_assertions) && std::env::var_os("OPENSEARCH_LOOK_INSIDE").is_some() {
        eprintln!("timing: {what}: {} ms", began.elapsed().as_millis());
    }
}
