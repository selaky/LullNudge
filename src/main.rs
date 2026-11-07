#![windows_subsystem = "windows"]

mod autostart;
mod model;
mod native;

fn main() {
    std::panic::set_hook(Box::new(|panic| native::report_error(&panic.to_string())));
    if let Err(error) = native::run() {
        native::report_error(&error);
        std::process::exit(1);
    }
}
