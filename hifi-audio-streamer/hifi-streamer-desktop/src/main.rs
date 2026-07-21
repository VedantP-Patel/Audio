#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use tauri::{
    CustomMenuItem, GlobalShortcutManager, Manager, SystemTray, SystemTrayEvent, SystemTrayMenu,
    SystemTrayMenuItem,
};

#[derive(Clone, serde::Serialize)]
struct HotkeyPayload {
    action: String,
}

fn main() {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("info"));
    log::info!("── Starting Hi-Fi Lossless Studio Desktop App v5.0.0 ──");

    let tray_menu = SystemTrayMenu::new()
        .add_item(CustomMenuItem::new("show_receiver".to_string(), "🎧 Open Receiver Studio"))
        .add_item(CustomMenuItem::new("show_broadcaster".to_string(), "🎙️ Open Broadcaster Monitor"))
        .add_native_item(SystemTrayMenuItem::Separator)
        .add_item(CustomMenuItem::new("toggle_mute".to_string(), "🔇 Toggle Mute (Ctrl+Alt+M)"))
        .add_item(CustomMenuItem::new("cycle_preset".to_string(), "⚡ Cycle DSP Preset (Ctrl+Alt+P)"))
        .add_native_item(SystemTrayMenuItem::Separator)
        .add_item(CustomMenuItem::new("quit".to_string(), "❌ Exit Studio"));

    let system_tray = SystemTray::new().with_menu(tray_menu);

    tauri::Builder::default()
        .system_tray(system_tray)
        .on_system_tray_event(|app, event| match event {
            SystemTrayEvent::MenuItemClick { id, .. } => match id.as_str() {
                "show_receiver" => {
                    if let Some(window) = app.get_window("main") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    }
                }
                "show_broadcaster" => {
                    let _ = tauri::WindowBuilder::new(
                        app,
                        "broadcaster",
                        tauri::WindowUrl::External("http://localhost:3000/broadcaster.html".parse().unwrap()),
                    )
                    .title("Hi-Fi Broadcaster Monitor v5.0.0")
                    .inner_size(1400.0, 900.0)
                    .build();
                }
                "toggle_mute" => {
                    let _ = app.emit_all("global-hotkey", HotkeyPayload { action: "toggle_mute".to_string() });
                }
                "cycle_preset" => {
                    let _ = app.emit_all("global-hotkey", HotkeyPayload { action: "cycle_preset".to_string() });
                }
                "quit" => {
                    std::process::exit(0);
                }
                _ => {}
            },
            SystemTrayEvent::DoubleClick { .. } => {
                if let Some(window) = app.get_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            _ => {}
        })
        .setup(|app| {
            let mut shortcut_manager = app.global_shortcut_manager();
            let handle = app.handle();

            let _ = shortcut_manager.register("Ctrl+Alt+M", move || {
                let _ = handle.emit_all("global-hotkey", HotkeyPayload { action: "toggle_mute".to_string() });
            });

            let handle_p = app.handle();
            let _ = shortcut_manager.register("Ctrl+Alt+P", move || {
                let _ = handle_p.emit_all("global-hotkey", HotkeyPayload { action: "cycle_preset".to_string() });
            });

            // Register F13-F24 and Media Keys if supported
            let handle_f = app.handle();
            let _ = shortcut_manager.register("F13", move || {
                let _ = handle_f.emit_all("global-hotkey", HotkeyPayload { action: "f13_trigger".to_string() });
            });

            log::info!("✔ Global system hotkeys (Ctrl+Alt+M, Ctrl+Alt+P, F13) and System Tray dock registered.");
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
