#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;
mod config;
mod details;
mod events;
mod git;
mod i18n;
mod links;
mod pulls;
mod repo_paths;
mod repositories;
mod scheduler;
mod sync;
mod sync_state;

use scheduler::{get_sync_status, get_syncing_repos};
use sync::{get_sync_activity, sync_now};
use sync_state::SyncState;

use repositories::{
    add_repository, cancel_clone, fetch_remote_branches, pick_repository_folder, remove_repository,
    suggest_clone_path, update_repository, validate_local_path, RepoOperations,
};

use auth::{check_git_available, clear_manual_token, set_manual_token, verify_github_connection};
use auto_launch::{AutoLaunch, WindowsEnableMode};
use config::{AppConfig, CloseAction, CloseBehavior, ConfigStore};
use i18n::{effective, render, Message, AUTO};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WindowEvent,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_notification::NotificationExt;

const MAIN: &str = "main";
const CLOSE_REQUESTED: &str = "app://close-requested";
const HIDE_ERROR: &str = "error.window_hide";

#[derive(Clone, serde::Serialize)]
struct Warning<'a> {
    level: &'static str,
    #[serde(flatten)]
    message: &'a Message,
}

fn warn(app: &AppHandle, message: &Message) {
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

#[tauri::command]
fn get_sync_state_warning(state: State<'_, SyncState>) -> Option<Message> {
    state.warning().cloned()
}

fn autostart_writer(app: &AppHandle) -> Result<AutoLaunch, Message> {
    let error = "error.autostart_prepare";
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

fn apply_autostart(writer: &AutoLaunch, enabled: bool) -> Result<(), Message> {
    let result = if enabled {
        writer.enable()
    } else {
        writer.disable()
    };
    result.map_err(|_| "error.autostart_write".into())
}

#[tauri::command]
fn save_config(
    app: AppHandle,
    store: State<'_, ConfigStore>,
    mut config: AppConfig,
) -> Result<(), Message> {
    config.validate()?;
    let autostart = config.autostart;
    let save = || {
        store.update(|current| {
            config.language.clone_from(&current.language);
            config.repositories.clone_from(&current.repositories);
            *current = config;
        })
    };
    if store.get().autostart == autostart {
        return save();
    }
    let previous = app
        .autolaunch()
        .is_enabled()
        .map_err(|_| "error.autostart_read")?;
    let writer = autostart_writer(&app)?;
    let outcome = apply_autostart(&writer, autostart).and_then(|()| save());
    if outcome.is_err() && apply_autostart(&writer, previous).is_err() {
        return Err("error.autostart_rollback".into());
    }
    outcome
}

#[tauri::command]
fn handle_close_action(
    app: AppHandle,
    store: State<'_, ConfigStore>,
    action: CloseAction,
    remember: bool,
) -> Result<(), Message> {
    let save_choice = || -> Result<(), Message> {
        if remember {
            store.update(|config| config.close_behavior = action.into())?;
        }
        Ok(())
    };
    match action {
        CloseAction::Tray => {
            save_choice()?;
            app.get_webview_window(MAIN)
                .ok_or(HIDE_ERROR)?
                .hide()
                .map_err(|_| HIDE_ERROR.into())
        }
        CloseAction::Exit => app
            .state::<RepoOperations>()
            .request_exit(&app, save_choice),
    }
}

fn exit_when_idle(app: &AppHandle) {
    if let Err(message) = app.state::<RepoOperations>().request_exit(app, || Ok(())) {
        show_main(app);
        warn(app, &message);
    }
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN) {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

struct TrayLabels {
    open: MenuItem<tauri::Wry>,
    sync: MenuItem<tauri::Wry>,
    exit: MenuItem<tauri::Wry>,
}

impl TrayLabels {
    fn translate(&self, locale: &str) -> tauri::Result<()> {
        self.open.set_text(render(locale, &"tray.open".into()))?;
        self.sync.set_text(render(locale, &"tray.sync".into()))?;
        self.exit.set_text(render(locale, &"tray.exit".into()))
    }
}

#[derive(serde::Serialize)]
struct Language {
    preference: String,
    locale: &'static str,
}

#[tauri::command]
fn get_language(store: State<'_, ConfigStore>) -> Language {
    let preference = store.language();
    let locale = effective(&preference);
    Language {
        preference: if preference == AUTO {
            preference
        } else {
            locale.to_owned()
        },
        locale,
    }
}

#[tauri::command]
fn set_language(
    store: State<'_, ConfigStore>,
    tray: State<'_, TrayLabels>,
    preference: String,
) -> Result<Language, Message> {
    if preference != AUTO && !i18n::supported(&preference) {
        return Err("error.language_unsupported".into());
    }
    let previous = get_language(store.clone());
    let locale = effective(&preference);
    let update = tray
        .translate(locale)
        .map_err(|_| Message::from("error.language_save"))
        .and_then(|()| store.update(|config| config.language.clone_from(&preference)));
    if let Err(error) = update {
        let _ = tray.translate(previous.locale);
        return Err(error);
    }
    Ok(Language { preference, locale })
}

fn create_tray(app: &AppHandle, locale: &str) -> tauri::Result<()> {
    let open = MenuItem::with_id(
        app,
        "open",
        render(locale, &"tray.open".into()),
        true,
        None::<&str>,
    )?;
    let sync = MenuItem::with_id(
        app,
        "sync",
        render(locale, &"tray.sync".into()),
        true,
        None::<&str>,
    )?;
    let exit = MenuItem::with_id(
        app,
        "exit",
        render(locale, &"tray.exit".into()),
        true,
        None::<&str>,
    )?;
    let menu = Menu::with_items(app, &[&open, &sync, &exit])?;
    let icon = app
        .default_window_icon()
        .ok_or(tauri::Error::AssetNotFound("RepoWarden".into()))?;

    TrayIconBuilder::with_id("repowarden")
        .icon(icon.clone())
        .tooltip("RepoWarden")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => show_main(app),
            "sync" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(message) = scheduler::run_now(&app, None).await {
                        warn(&app, &message);
                    }
                });
            }
            "exit" => exit_when_idle(app),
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
    app.manage(TrayLabels { open, sync, exit });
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
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let directory = app.path().app_config_dir()?;
            let sync = SyncState::open(&directory);
            let history = events::EventHistory::open(&directory);
            let config = ConfigStore::open(directory);
            let locale = effective(&config.language());
            create_tray(app.handle(), locale)?;
            if let Some(warning) = config.warning() {
                let _ = app
                    .notification()
                    .builder()
                    .title(render(locale, &"notification.configuration".into()))
                    .body(render(locale, warning))
                    .show();
            }
            app.manage(config);
            app.manage(sync);
            app.manage(history);
            app.manage(events::EventBatcher::default());
            app.manage(RepoOperations::default());
            app.manage(auth::GitHub::new().map_err(|error| std::io::Error::other(error.code))?);
            app.manage(scheduler::Scheduler::default());
            events::start(app.handle().clone());
            scheduler::start(app.handle().clone());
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
                            warn(app, &HIDE_ERROR.into());
                        }
                    }
                    CloseBehavior::Exit => exit_when_idle(app),
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            get_language,
            set_language,
            check_git_available,
            verify_github_connection,
            set_manual_token,
            clear_manual_token,
            handle_close_action,
            fetch_remote_branches,
            validate_local_path,
            pick_repository_folder,
            suggest_clone_path,
            add_repository,
            update_repository,
            remove_repository,
            cancel_clone,
            sync_now,
            get_sync_activity,
            get_sync_status,
            get_syncing_repos,
            get_sync_state_warning,
            events::get_events,
            events::get_events_warning,
            details::get_repo_details,
            links::open_external_link
        ])
        .run(tauri::generate_context!())
        .expect("Could not start the Tauri runtime");
}
