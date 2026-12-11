#![windows_subsystem = "windows"]

mod anim;
mod audio;
mod autostart;
mod bedtime;
mod model;
mod native;
mod power;
#[allow(dead_code, reason = "The presence API is wired into the app in Stage 2")]
mod presence;
mod updater;

fn main() {
    std::panic::set_hook(Box::new(|panic| native::report_error(&panic.to_string())));
    if let Err(error) = native::run() {
        native::report_error(&error);
        std::process::exit(1);
    }
}
