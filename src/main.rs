#![cfg_attr(not(windows), allow(dead_code))]
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("CPad only supports Windows.");

mod app;
mod command;
mod editor;

fn main() -> Result<(), cpui::Error> {
    cpui::run(
        cpui::Options::new("CPad")
            .size(1120, 720)
            .min_size(760, 480),
        app::CpadApp::default(),
    )
}
