//! Memoire on GPUI: the desktop app. Everything is in the library (`lib.rs`).

// A release build on Windows is a windowed app: no console window beside it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    memoire_gpui::run();
}
