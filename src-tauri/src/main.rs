#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;
mod config;

use auth::{check_git_available, clear_manual_token, set_manual_token, verify_github_connection};
use auto_launch::{AutoLaunch, WindowsEnableMode};
use config::{AppConfig, CloseAction, CloseBehavior, ConfigStore};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WindowEvent,
};
use tauri_plugin_autostart::ManagerExt;

const MAIN: &str = "main";
const CLOSE_REQUESTED: &str = "app://close-requested";
const HIDE_ERROR: &str = "Nie udało się ukryć okna w zasobniku.";

#[derive(Clone, serde::Serialize)]
struct Warning<'a> {
    level: &'static str,
    message: &'a str,
}

fn warn(app: &AppHandle, message: &str) {
    let _ = app.emit(
        "app://log-entry",
        Warning {
            level: "warning",
            message,
        },
    );
}

#[tauri::command]
fn get_config(app: AppHandle, store: State<'_, ConfigStore>) -> AppConfig {
    if let Some(message) = store.warning() {
        warn(&app, message);
    }
    store.get()
}

fn autostart_writer(app: &AppHandle) -> Result<AutoLaunch, &'static str> {
    let error = "Nie udało się przygotować autostartu Windows.";
    let exe = std::env::current_exe().map_err(|_| error)?;
    let path = exe.to_str().ok_or(error)?;
    // Wtyczka nie cytuje ścieżki EXE. Wpis Run musi być bezpieczny również w Program Files.
    Ok(AutoLaunch::new(
        &app.package_info().name,
        &format!("\"{path}\""),
        WindowsEnableMode::CurrentUser,
        &[] as &[&str],
    ))
}

fn apply_autostart(writer: &AutoLaunch, enabled: bool) -> Result<(), &'static str> {
    let result = if enabled {
        writer.enable()
    } else {
        writer.disable()
    };
    result.map_err(|_| "Nie udało się zmienić autostartu Windows.")
}

#[tauri::command]
fn save_config(
    app: AppHandle,
    store: State<'_, ConfigStore>,
    config: AppConfig,
) -> Result<(), String> {
    config.validate()?;
    if store.get().autostart == config.autostart {
        return store.update(|current| *current = config);
    }
    let previous = app
        .autolaunch()
        .is_enabled()
        .map_err(|_| "Nie udało się odczytać stanu autostartu Windows.")?;
    let writer = autostart_writer(&app)?;
    let outcome = apply_autostart(&writer, config.autostart)
        .map_err(String::from)
        .and_then(|()| store.update(|current| *current = config));
    if let Err(error) = outcome {
        if apply_autostart(&writer, previous).is_err() {
            return Err(format!(
                "{error} Nie udało się przywrócić poprzedniego stanu autostartu Windows."
            ));
        }
        return Err(error);
    }
    Ok(())
}

#[tauri::command]
fn handle_close_action(
    app: AppHandle,
    store: State<'_, ConfigStore>,
    action: CloseAction,
    remember: bool,
) -> Result<(), String> {
    if remember {
        store.update(|config| config.close_behavior = action.into())?;
    }
    match action {
        CloseAction::Tray => app
            .get_webview_window(MAIN)
            .ok_or(HIDE_ERROR)?
            .hide()
            .map_err(|_| HIDE_ERROR.to_owned()),
        CloseAction::Exit => {
            app.exit(0);
            Ok(())
        }
    }
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Otwórz RepoWarden", true, None::<&str>)?;
    let sync = MenuItem::with_id(app, "sync", "Synchronizuj teraz", false, None::<&str>)?;
    let exit = MenuItem::with_id(app, "exit", "Zakończ", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &sync, &exit])?;
    let icon = app
        .default_window_icon()
        .ok_or(tauri::Error::AssetNotFound("Ikona RepoWarden".into()))?;

    TrayIconBuilder::with_id("repowarden")
        .icon(icon.clone())
        .tooltip("RepoWarden")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main(app),
            "exit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_main(app)
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_autostart::Builder::new().build())
        .setup(|app| {
            app.manage(ConfigStore::open(app.path().app_config_dir()?));
            create_tray(app.handle())?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != MAIN {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let app = window.app_handle();
                match app.state::<ConfigStore>().close_behavior() {
                    CloseBehavior::Ask => {
                        let _ = window.emit(CLOSE_REQUESTED, ());
                    }
                    CloseBehavior::Tray => {
                        if window.hide().is_err() {
                            warn(app, HIDE_ERROR);
                        }
                    }
                    CloseBehavior::Exit => app.exit(0),
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            check_git_available,
            verify_github_connection,
            set_manual_token,
            clear_manual_token,
            handle_close_action
        ])
        .run(tauri::generate_context!())
        .expect("Nie udało się uruchomić RepoWarden");
}
