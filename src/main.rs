#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod downloader;
mod logger;
mod service;
mod sql;
mod ui;

use eframe::egui;
use std::sync::Arc;

fn main() -> eframe::Result<()> {
    let icon = Arc::new(ui::theme::load_window_icon());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Devtools — Local Dev Server Manager")
            .with_icon(icon)
            .with_inner_size([960.0, 610.0])
            .with_min_inner_size([800.0, 500.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Devtools",
        options,
        Box::new(|cc| Ok(Box::new(ui::DevtoolsApp::new(cc)))),
    )
}
