#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

use tauri::{Manager, Emitter};
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut, ShortcutState, GlobalShortcutExt};
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{TrayIconBuilder, MouseButton, MouseButtonState, TrayIconEvent};
use tauri::WebviewUrl;
use tauri::WebviewWindowBuilder;

#[derive(Clone, serde::Serialize)]
struct HotkeyPayload {
    action: String,
}

#[tauri::command]
fn toggle_hud_mode(window: tauri::Window, enable: bool) {
    if enable {
        let _ = window.set_decorations(false);
        let _ = window.set_always_on_top(true);
        // Smaller window size for HUD
        let _ = window.set_size(tauri::Size::Physical(tauri::PhysicalSize { width: 800, height: 320 }));
    } else {
        let _ = window.set_decorations(true);
        let _ = window.set_always_on_top(false);
        // Standard window size
        let _ = window.set_size(tauri::Size::Physical(tauri::PhysicalSize { width: 1400, height: 900 }));
    }
}

fn main() {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("info"));
    log::info!("── Starting Hi-Fi Lossless Studio Desktop App v7.0.0 ──");

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![toggle_hud_mode])
        .plugin(tauri_plugin_shell::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() == ShortcutState::Pressed {
                        let action = if shortcut.matches(Modifiers::CONTROL | Modifiers::ALT, Code::KeyM) {
                            "toggle_mute"
                        } else if shortcut.matches(Modifiers::CONTROL | Modifiers::ALT, Code::KeyP) {
                            "cycle_preset"
                        } else if shortcut.matches(Modifiers::empty(), Code::F13) {
                            "f13_trigger"
                        } else {
                            ""
                        };

                        if !action.is_empty() {
                            let _ = app.emit("global-hotkey", HotkeyPayload {
                                action: action.to_string(),
                            });
                        }
                    }
                })
                .build(),
        )
        .setup(|app| {
            let ctrl_alt_m = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyM);
            let ctrl_alt_p = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyP);
            let f13 = Shortcut::new(None, Code::F13);
            
            let _ = app.global_shortcut().register(ctrl_alt_m);
            let _ = app.global_shortcut().register(ctrl_alt_p);
            let _ = app.global_shortcut().register(f13);
            
            // Build tray menu
            let show_receiver = MenuItemBuilder::new("🎧 Open Receiver Studio").id("show_receiver").build(app)?;
            let show_broadcaster = MenuItemBuilder::new("🎙️ Open Broadcaster Monitor").id("show_broadcaster").build(app)?;
            let toggle_mute = MenuItemBuilder::new("🔇 Toggle Mute (Ctrl+Alt+M)").id("toggle_mute").build(app)?;
            let cycle_preset = MenuItemBuilder::new("⚡ Cycle DSP Preset (Ctrl+Alt+P)").id("cycle_preset").build(app)?;
            let quit = MenuItemBuilder::new("❌ Exit Studio").id("quit").build(app)?;
            
            let menu = MenuBuilder::new(app)
                .item(&show_receiver)
                .item(&show_broadcaster)
                .separator()
                .item(&toggle_mute)
                .item(&cycle_preset)
                .separator()
                .item(&quit)
                .build()?;
                
            let _tray = TrayIconBuilder::new()
                .menu(&menu)
                .on_menu_event(|app, event| {
                    match event.id().as_ref() {
                        "show_receiver" => {
                            if let Some(window) = app.get_webview_window("main") {
                                let _ = window.show();
                                let _ = window.set_focus();
                            }
                        }
                        "show_broadcaster" => {
                            let _ = WebviewWindowBuilder::new(
                                app,
                                "broadcaster",
                                WebviewUrl::External("http://localhost:3000/broadcaster.html".parse().unwrap())
                            )
                            .title("Hi-Fi Broadcaster Monitor v7.0.0")
                            .inner_size(1400.0, 900.0)
                            .build();
                        }
                        "toggle_mute" => {
                            let _ = app.emit("global-hotkey", HotkeyPayload { action: "toggle_mute".to_string() });
                        }
                        "cycle_preset" => {
                            let _ = app.emit("global-hotkey", HotkeyPayload { action: "cycle_preset".to_string() });
                        }
                        "quit" => {
                            std::process::exit(0);
                        }
                        _ => {}
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click { button, button_state, .. } = event {
                        if button == MouseButton::Left && button_state == MouseButtonState::Up {
                            if let Some(window) = tray.app_handle().get_webview_window("main") {
                                let _ = window.show();
                                let _ = window.set_focus();
                            }
                        }
                    }
                })
                .build(app)?;
                
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
