//! The logic behind the local AI features. No user interface, and nothing here talks to any
//! computer but this one.
//!
//! Model replies, page text and add-ons are all treated as hostile: they are capped, checked
//! and never obeyed.

pub mod addons;
pub mod agent;
pub mod model;
pub mod tasks;
mod text;
pub mod voice;
pub mod words;
