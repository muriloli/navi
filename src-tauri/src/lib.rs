mod ai;
mod audio;
mod claude_code;
mod discord;
mod display;
mod dock;
mod focus;
mod gamemode;
mod github;
mod gmail;
mod google;
mod island;
mod mcp;
mod media;
mod notifications;
mod oauth;
mod obsidian;
mod pc;
mod rgb;
mod secrets;
mod settings;
mod shortcut;
mod spotify;
mod system;
mod tasks;
mod voice;
mod wake;
mod whatsapp;
mod worklog;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::utils::config::WindowEffectsConfig;
use tauri::window::Effect;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

/// Joins the thread to the multithreaded COM apartment. Safe to call repeatedly;
/// an already-initialized apartment of another mode is left alone.
pub(crate) fn com_init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

// Async: building a window inside a sync command can deadlock on Windows.
#[tauri::command]
async fn open_settings(app: AppHandle) -> Result<(), String> {
    show_settings(&app)
}

fn show_settings(app: &AppHandle) -> Result<(), String> {
    if let Some(window) = app.get_webview_window("settings") {
        let _ = window.unminimize();
        return window.set_focus().map_err(|e| e.to_string());
    }
    WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("index.html#settings".into()))
        .title("Navi — Configurações")
        .inner_size(900.0, 620.0)
        .min_inner_size(720.0, 480.0)
        .center()
        .transparent(true)
        .theme(Some(tauri::Theme::Dark))
        .effects(WindowEffectsConfig { effects: vec![Effect::Mica], ..Default::default() })
        .build()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let settings = MenuItem::with_id(app, "settings", "Configurações", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Sair", true, None::<&str>)?;
    let mut tray = TrayIconBuilder::new()
        .tooltip("Navi")
        .menu(&Menu::with_items(app, &[&settings, &quit])?)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "settings" => {
                let _ = show_settings(app);
            }
            "quit" => {
                let _ = focus::focus_dnd_end();
                display::restore();
                gamemode::restore();
                dock::restore_taskbar();
                app.exit(0);
            }
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

/// Entry point of the elevated helper the installer's scheduled tasks start.
pub fn game_mode_admin(on: bool) {
    gamemode::admin(on);
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, None))
        .plugin(shortcut::plugin())
        .invoke_handler(tauri::generate_handler![
            open_settings,
            shortcut::shortcut_conflicts,
            island::set_island_rect,
            island::is_backdrop_dark,
            island::island_presence,
            github::github_month,
            gamemode::game_mode,
            gamemode::game_mode_state,
            dock::dock_windows,
            dock::dock_pinned,
            dock::dock_icon,
            dock::dock_focus,
            dock::dock_launch,
            dock::dock_rect,
            discord::discord_state,
            discord::discord_connect,
            discord::discord_remove_account,
            discord::discord_set_user,
            discord::discord_set_self,
            display::display_active,
            display::display_preview,
            island::island_glass,
            island::island_backdrop,
            settings::load_settings,
            settings::save_settings,
            media::media_state,
            media::media_art,
            media::media_play_pause,
            media::media_next,
            media::media_previous,
            media::media_seek,
            audio::get_volume,
            audio::set_volume,
            audio::toggle_mute,
            system::get_system_stats,
            system::get_battery,
            system::get_brightness,
            system::set_brightness,
            system::get_autostart,
            system::set_autostart,
            notifications::activate_app,
            secrets::set_secret,
            secrets::has_secret,
            secrets::delete_secret,
            ai::ai_send,
            ai::ai_cancel,
            ai::ai_reset,
            ai::ai_confirm,
            ai::open_action_log,
            ai::cost::api_cost,
            google::google_connect,
            google::google_disconnect,
            google::calendar_upcoming,
            gmail::gmail_new,
            spotify::spotify_connect,
            spotify::spotify_disconnect,
            spotify::spotify_now,
            spotify::spotify_like,
            spotify::spotify_devices,
            spotify::spotify_transfer,
            spotify::spotify_play,
            spotify::spotify_skip,
            spotify::spotify_play_track,
            spotify::spotify_taste_update,
            spotify::lyrics,
            whatsapp::whatsapp_pair,
            tasks::tasks_load,
            tasks::tasks_save,
            claude_code::claude_sessions,
            obsidian::memory_graph,
            obsidian::memory_open,
            focus::focus_dnd_begin,
            focus::focus_dnd_end,
            voice::voice_listen,
            voice::voice_stop,
            voice::voice_ready,
            voice::voice_install,
            mcp::mcp_status,
        ])
        .setup(|app| {
            let handle = app.handle();
            settings::init(handle);
            build_tray(handle)?;
            gamemode::recover();
            shortcut::apply(handle, &settings::read());
            wake::apply(handle, &settings::read());
            island::apply(&settings::read());
            island::start(handle);
            display::apply(&settings::read());
            display::start(handle);
            discord::apply(&settings::read());
            discord::start(handle);
            media::start(handle);
            audio::start(handle);
            notifications::start(handle);
            claude_code::start(handle);
            tasks::start(handle);
            spotify::start(handle);
            dock::apply(handle, &settings::read());
            dock::start(handle);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
