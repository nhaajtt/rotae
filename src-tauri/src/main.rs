#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Some(code) = rotae_lib::setup_command() {
        std::process::exit(code);
    }
    rotae_lib::run()
}
