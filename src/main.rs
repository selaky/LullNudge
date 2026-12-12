#![windows_subsystem = "windows"]

pub mod anim;
mod audio;
mod autostart;
mod bedtime;
pub mod config;
pub mod model;
mod native;
mod power;
mod presence;
mod updater;

fn main() {
    std::panic::set_hook(Box::new(|panic| native::report_error(&panic.to_string())));
    if let Err(error) = native::run() {
        native::report_error(&error);
        std::process::exit(1);
    }
}
