// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "--game-mode-admin") {
        return ilha_lib::game_mode_admin(args.get(2).is_some_and(|a| a == "on"));
    }
    ilha_lib::run()
}
