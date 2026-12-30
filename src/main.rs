#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("CPad only supports Windows.");

mod app;
mod command;
mod editor;

fn main() -> Result<(), cpui::Error> {
    let mut options = cpui::Options::new("CPad")
        .size(1000, 680)
        .min_size(760, 480)
        .centered();
    if let Ok(icon) = cpui::Bitmap::from_png(include_bytes!("../assets/cpad.png")) {
        options = options.icon(icon);
    }
    cpui::run(options, app::CpadApp::default())
}
