//! The vuoro app: the engine in the tray, and a settings window on demand.
//!
//! One binary does everything. With a command (`vuoro run`, `vuoro
//! monitors`, …) it is the CLI and never touches the GUI. Without one it
//! starts the tray, runs the engine on a thread, and opens the settings
//! window when asked. Closing the window destroys its webview, so all that
//! stays running is the tray and the engine.

mod setup;
mod updates;

use std::sync::Mutex;
use std::time::Duration;

use clap::Parser;
use serde::Serialize;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, Wry};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tracing::{error, info};
use vuoro_core::engine::{Command, EngineHandle, Event, Presence};
use vuoro_core::inputs::{KNOWN_INPUTS, input_name};
use vuoro_core::{Config, Engine, MonitorInfo, UsbDevice, monitor, usb};

type Res<T> = Result<T, String>;

const TRAY_ID: &str = "vuoro";

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Run blocking hardware work off the UI thread.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(err)?
        .map_err(|e| format!("{e:#}"))
}

// ---- state shared by the engine, the tray and the window -------------------

#[derive(Debug, Clone, Default, Serialize)]
struct Status {
    /// The engine is up (it takes a few seconds to find monitors).
    running: bool,
    /// Why it is not running, e.g. another vuoro holds the lock.
    error: Option<String>,
    presence: Option<Presence>,
    paused: bool,
    /// The last switch, for the tray and the window.
    last: Option<String>,
}

struct TrayItems {
    status: MenuItem<Wry>,
    pause: CheckMenuItem<Wry>,
    update: MenuItem<Wry>,
}

/// The tray's update entry follows the update status.
pub(crate) fn set_update_menu(app: &AppHandle, s: &updates::UpdateStatus) {
    let state = app.state::<AppState>();
    let tray = state.tray.lock().unwrap();
    let Some(items) = tray.as_ref() else { return };
    let (text, enabled) = if !s.supported {
        (format!("vuoro {}", s.current), false)
    } else if s.installing {
        ("Updating…".to_string(), false)
    } else if let Some(v) = &s.available {
        (format!("Install update {v} and restart"), true)
    } else if s.checking {
        ("Checking for updates…".to_string(), false)
    } else {
        (format!("Check for updates (vuoro {})", s.current), true)
    };
    let _ = items.update.set_text(text);
    let _ = items.update.set_enabled(enabled);
}

#[derive(Default)]
struct AppState {
    engine: Mutex<Option<EngineHandle>>,
    status: Mutex<Status>,
    tray: Mutex<Option<TrayItems>>,
}

fn status_line(s: &Status) -> String {
    if let Some(e) = &s.error {
        return format!("Not running: {e}");
    }
    if !s.running {
        return "Starting…".into();
    }
    if s.paused {
        return "Paused".into();
    }
    match s.presence {
        Some(Presence::Here) => "Desk is here".into(),
        Some(Presence::Away) => "Desk is away".into(),
        None => "No triggers set".into(),
    }
}

/// Push the status to the tray and to an open window.
fn publish(app: &AppHandle) {
    let state = app.state::<AppState>();
    let status = state.status.lock().unwrap().clone();
    let line = status_line(&status);
    if let Some(items) = state.tray.lock().unwrap().as_ref() {
        let _ = items.status.set_text(&line);
        let _ = items.pause.set_checked(status.paused);
    }
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let tip = match &status.last {
            Some(l) => format!("vuoro · {line}\n{l}"),
            None => format!("vuoro · {line}"),
        };
        let _ = tray.set_tooltip(Some(tip));
    }
    let _ = app.emit("status", status);
}

fn on_engine_event(app: &AppHandle, ev: Event) {
    {
        let state = app.state::<AppState>();
        let mut s = state.status.lock().unwrap();
        match &ev {
            Event::Presence { presence } => s.presence = *presence,
            Event::Paused { paused } => s.paused = *paused,
            Event::Switched {
                monitor, message, ..
            } => s.last = Some(format!("{monitor} {message}")),
            Event::ConfigReloaded => {}
        }
    }
    let _ = app.emit("engine", &ev);
    publish(app);
}

/// Start the engine on its own thread; finding monitors takes seconds.
fn start_engine(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let emitter = app.clone();
        let started = Engine::spawn(Config::default_path(), move |ev| {
            on_engine_event(&emitter, ev)
        });
        let state = app.state::<AppState>();
        match started {
            Ok((handle, join)) => {
                *state.engine.lock().unwrap() = Some(handle);
                {
                    let mut s = state.status.lock().unwrap();
                    s.running = true;
                    s.error = None;
                }
                publish(&app);
                if let Ok(Err(e)) = join.join() {
                    error!("engine stopped: {e:#}");
                    let mut s = state.status.lock().unwrap();
                    s.running = false;
                    s.error = Some(format!("{e:#}"));
                }
                *state.engine.lock().unwrap() = None;
            }
            Err(e) => {
                error!("engine failed to start: {e:#}");
                let mut s = state.status.lock().unwrap();
                s.running = false;
                s.error = Some(format!("{e:#}"));
            }
        }
        publish(&app);
    });
}

fn with_engine(app: &AppHandle, f: impl FnOnce(&EngineHandle)) {
    if let Some(h) = app.state::<AppState>().engine.lock().unwrap().as_ref() {
        f(h);
    }
}

// ---- window and tray ---------------------------------------------------------

fn open_settings(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    if let Err(e) = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title("vuoro")
        .inner_size(760.0, 700.0)
        .min_inner_size(560.0, 480.0)
        .build()
    {
        error!("opening the settings window: {e}");
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let status = MenuItem::with_id(app, "status", "Starting…", false, None::<&str>)?;
    let here = MenuItem::with_id(
        app,
        "here",
        "Switch monitors to this computer",
        true,
        None::<&str>,
    )?;
    let away = MenuItem::with_id(
        app,
        "away",
        "Send monitors to the other computer",
        true,
        None::<&str>,
    )?;
    let pause = CheckMenuItem::with_id(
        app,
        "pause",
        "Pause automatic switching",
        true,
        false,
        None::<&str>,
    )?;
    let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
    let update = MenuItem::with_id(app, "update", "Check for updates", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit vuoro", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(
        app,
        &[
            &status, &sep1, &here, &away, &pause, &sep2, &settings, &update, &quit,
        ],
    )?;

    TrayIconBuilder::with_id(TRAY_ID)
        // Shown by StatusNotifier hosts; without it they show the id.
        .title("vuoro")
        .icon(app.default_window_icon().cloned().expect("bundled icon"))
        .tooltip("vuoro")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "here" => with_engine(app, |h| h.send(Command::Apply(Presence::Here))),
            "away" => with_engine(app, |h| h.send(Command::Apply(Presence::Away))),
            "pause" => {
                let paused = !app.state::<AppState>().status.lock().unwrap().paused;
                set_paused_inner(app, paused);
            }
            "settings" => open_settings(app),
            "update" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if updates::status(&app).available.is_some() {
                        updates::install_now(&app).await;
                    } else {
                        updates::check(&app, false).await;
                    }
                });
            }
            "quit" => {
                with_engine(app, |h| h.send(Command::Stop));
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                open_settings(tray.app_handle());
            }
        })
        .build(app)?;

    *app.state::<AppState>().tray.lock().unwrap() = Some(TrayItems {
        status,
        pause,
        update,
    });
    Ok(())
}

fn set_paused_inner(app: &AppHandle, paused: bool) {
    with_engine(app, |h| h.set_paused(paused));
    app.state::<AppState>().status.lock().unwrap().paused = paused;
    publish(app);
}

// ---- commands for the settings window ---------------------------------------

#[derive(Serialize)]
struct InputOption {
    value: u16,
    name: &'static str,
}

#[tauri::command]
fn known_inputs() -> Vec<InputOption> {
    KNOWN_INPUTS
        .iter()
        .map(|(value, name)| InputOption {
            value: *value,
            name,
        })
        .collect()
}

/// Monitors, from the engine's open handles when it runs (instant), else by
/// enumerating (seconds). `rescan` looks for monitors again first; `caps`
/// adds each monitor's advertised inputs.
#[tauri::command]
async fn list_monitors(app: AppHandle, rescan: bool, caps: bool) -> Res<Vec<MonitorInfo>> {
    let engine = app.state::<AppState>().engine.lock().unwrap().clone();
    blocking(move || {
        if let Some(h) = engine {
            if rescan {
                h.send(Command::Rescan);
            }
            let (tx, rx) = std::sync::mpsc::channel();
            h.send(Command::ListMonitors { caps, reply: tx });
            // The engine may be busy switching; enumerating would race it.
            if let Ok(list) = rx.recv_timeout(Duration::from_secs(30)) {
                return Ok(list);
            }
        }
        Ok(monitor::list(caps))
    })
    .await
}

#[tauri::command]
async fn list_usb() -> Res<Vec<UsbDevice>> {
    blocking(usb::list).await
}

#[tauri::command]
fn config_path() -> String {
    Config::default_path().display().to_string()
}

#[tauri::command]
fn load_config() -> Res<Config> {
    Config::load(&Config::default_path()).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn save_config(config: Config) -> Res<()> {
    config
        .save(&Config::default_path())
        .map_err(|e| format!("{e:#}"))
}

/// "here", "away", or "none" when no triggers are set, for a config that
/// may not be saved yet.
#[tauri::command]
async fn presence(config: Config) -> Res<&'static str> {
    blocking(move || {
        Ok(match vuoro_core::engine::presence(&config, &usb::list()?) {
            Some(p) => p.as_str(),
            None => "none",
        })
    })
    .await
}

#[tauri::command]
fn engine_status(state: tauri::State<AppState>) -> Status {
    state.status.lock().unwrap().clone()
}

#[tauri::command]
fn set_paused(app: AppHandle, paused: bool) {
    set_paused_inner(&app, paused);
}

#[tauri::command]
fn apply_now(app: AppHandle, side: Presence) {
    with_engine(&app, |h| h.send(Command::Apply(side)));
}

#[tauri::command]
fn get_autostart(app: AppHandle) -> Res<bool> {
    app.autolaunch().is_enabled().map_err(err)
}

#[tauri::command]
fn set_autostart(app: AppHandle, enabled: bool) -> Res<bool> {
    let al = app.autolaunch();
    if enabled { al.enable() } else { al.disable() }.map_err(err)?;
    al.is_enabled().map_err(err)
}

#[tauri::command]
fn update_status(app: AppHandle) -> updates::UpdateStatus {
    updates::status(&app)
}

#[tauri::command]
async fn check_update(app: AppHandle) -> updates::UpdateStatus {
    updates::check(&app, false).await;
    updates::status(&app)
}

#[tauri::command]
async fn install_update(app: AppHandle) {
    updates::install_now(&app).await;
}

#[tauri::command]
fn system_check() -> setup::SystemCheck {
    setup::check()
}

#[tauri::command]
async fn fix_ddc_access(app: AppHandle) -> Res<setup::SystemCheck> {
    let check = blocking(setup::fix_ddc_access).await?;
    with_engine(&app, |h| h.send(Command::Rescan));
    Ok(check)
}

/// Show `input` on the monitor for `seconds`, then go back to the input it
/// had. Lets the user find which value is which port without getting stuck
/// on a black screen.
#[tauri::command]
async fn try_input(key: String, input: u16, seconds: u64) -> Res<String> {
    blocking(move || {
        let mut monitors = monitor::Monitors::new();
        let before = monitors.current_input(&key).ok();
        monitors.switch(&key, input, false)?;
        std::thread::sleep(Duration::from_secs(seconds));
        if let Some(b) = before {
            monitors.switch(&key, b, true)?;
            return Ok(format!("Back on {}", input_name(b)));
        }
        Ok(format!("Sent {}", input_name(input)))
    })
    .await
}

// ---- entry -------------------------------------------------------------------

pub fn main_entry() {
    vuoro::init_logging();
    let cli = vuoro::Cli::parse();
    if let Some(cmd) = cli.cmd {
        if let Err(e) = vuoro::run(cmd, cli.config) {
            eprintln!("error: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(path) = cli.config {
        // SAFETY: no other thread exists yet.
        unsafe { std::env::set_var("VUORO_CONFIG", path) };
    }
    run_app(cli.hidden);
}

fn run_app(hidden: bool) {
    let app = tauri::Builder::default()
        // Must come first: a second launch only opens the first one's window.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            open_settings(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState::default())
        .manage(updates::Updates::default())
        .invoke_handler(tauri::generate_handler![
            known_inputs,
            list_monitors,
            list_usb,
            config_path,
            load_config,
            save_config,
            presence,
            engine_status,
            set_paused,
            apply_now,
            get_autostart,
            set_autostart,
            system_check,
            fix_ddc_access,
            try_input,
            update_status,
            check_update,
            install_update
        ])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            build_tray(app.handle())?;
            start_engine(app.handle());
            updates::init(app.handle());
            let first_run = Config::load(&Config::default_path())
                .map(|c| c.triggers.is_empty())
                .unwrap_or(true);
            if !hidden || first_run {
                open_settings(app.handle());
            }
            info!("vuoro is in the tray");
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building vuoro");

    app.run(|_app, event| {
        // Closing the last window keeps vuoro running in the tray; only
        // "Quit" (an explicit exit code) ends it.
        if let RunEvent::ExitRequested {
            api, code: None, ..
        } = event
        {
            api.prevent_exit();
        }
    });
}
