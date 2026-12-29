//! Local models: talking to Ollama, and choosing a model for this computer.

mod client;
mod hardware;

pub use client::{Cancel, InstalledModel, Limits, ModelError, OllamaClient, DEFAULT_URL};
pub use hardware::{catalogue, recommend, total_ram, ModelChoice, ModelSize};
