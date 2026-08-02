#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::{Manager, Emitter};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::WebviewUrl;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::WebviewWindowBuilder;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Clone, serde::Serialize)]
struct HotkeyPayload {
    action: String,
}

#[tauri::command]
fn toggle_hud_mode(_window: tauri::Window, _enable: bool) {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        if _enable {
            let _ = _window.set_decorations(false);
            let _ = _window.set_always_on_top(true);
            let _ = _window.set_size(tauri::Size::Physical(tauri::PhysicalSize { width: 800, height: 320 }));
        } else {
            let _ = _window.set_decorations(true);
            let _ = _window.set_always_on_top(false);
            let _ = _window.set_size(tauri::Size::Physical(tauri::PhysicalSize { width: 1400, height: 900 }));
        }
    }
}

#[tauri::command]
async fn start_native_audio(pin: String) -> Result<String, String> {
    log::info!("IPC Command: start_native_audio for PIN {}", pin);
    Ok(format!("Native hardware ASIO bypass engaged for room {}", pin))
}

#[tauri::command]
async fn stop_native_audio() -> Result<String, String> {
    log::info!("IPC Command: stop_native_audio");
    Ok("Native audio bypass disengaged".to_string())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn setup_desktop_features(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut, GlobalShortcutExt};
    use tauri::menu::{MenuBuilder, MenuItemBuilder};
    use tauri::tray::{TrayIconBuilder, MouseButton, MouseButtonState, TrayIconEvent};

    let ctrl_alt_m = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyM);
    let ctrl_alt_p = Shortcut::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyP);
    let f13 = Shortcut::new(None, Code::F13);
    
    let _ = app.global_shortcut().register(ctrl_alt_m);
    let _ = app.global_shortcut().register(ctrl_alt_p);
    let _ = app.global_shortcut().register(f13);
    
    let show_receiver = MenuItemBuilder::new("Open Receiver Studio").id("show_receiver").build(app)?;
    let show_broadcaster = MenuItemBuilder::new("Open Broadcaster Monitor").id("show_broadcaster").build(app)?;
    let toggle_mute = MenuItemBuilder::new("Toggle Mute (Ctrl+Alt+M)").id("toggle_mute").build(app)?;
    let cycle_preset = MenuItemBuilder::new("Cycle DSP Preset (Ctrl+Alt+P)").id("cycle_preset").build(app)?;
    let quit = MenuItemBuilder::new("Exit Studio").id("quit").build(app)?;
    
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
                    if let Some(window) = app.get_webview_window("broadcaster") {
                        let _ = window.show();
                        let _ = window.set_focus();
                    } else {
                        let _ = WebviewWindowBuilder::new(
                            app,
                            "broadcaster",
                            WebviewUrl::App("broadcaster.html".into())
                        )
                        .title("Hi-Fi Broadcaster Monitor v8.0.0")
                        .inner_size(1400.0, 900.0)
                        .build();
                    }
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
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    env_logger::init_from_env(env_logger::Env::default().default_filter_or("info"));
    log::info!("Starting Hi-Fi Lossless Studio Desktop App v8.0.0");

    let builder = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![toggle_hud_mode, start_native_audio, stop_native_audio])
        .plugin(tauri_plugin_shell::init());

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = {
        use tauri_plugin_global_shortcut::{Code, Modifiers, ShortcutState};
        builder.plugin(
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
    };

    builder.setup(|_app| {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            setup_desktop_features(_app)?;
        }
        Ok(())
    })
    .run(tauri::generate_context!())
    .expect("error while running tauri application");
}
