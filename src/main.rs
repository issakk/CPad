#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("CPad only supports Windows.");

mod app;
mod command;
mod editor;

fn main() -> Result<(), cpui::Error> {
    cpui::run(
        cpui::Options::new("CPad")
            .size(1000, 680)
            .min_size(760, 480)
            .centered(),
        app::CpadApp::default(),
    )
}
