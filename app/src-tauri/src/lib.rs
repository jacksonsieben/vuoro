//! The settings window. It only edits the config file; the `vuoro run`
//! daemon notices the change and reloads it.

use std::time::Duration;

use serde::Serialize;
use vuoro_core::inputs::{KNOWN_INPUTS, input_name};
use vuoro_core::{Config, MonitorInfo, UsbDevice, engine, monitor, usb};

type Res<T> = Result<T, String>;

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

#[tauri::command]
async fn list_monitors() -> Res<Vec<MonitorInfo>> {
    blocking(|| Ok(monitor::list(true))).await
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

/// "here", "away", or "none" when no triggers are set.
#[tauri::command]
async fn presence(config: Config) -> Res<&'static str> {
    blocking(move || {
        Ok(match engine::presence(&config, &usb::list()?) {
            Some(engine::Presence::Here) => "here",
            Some(engine::Presence::Away) => "away",
            None => "none",
        })
    })
    .await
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            known_inputs,
            list_monitors,
            list_usb,
            config_path,
            load_config,
            save_config,
            presence,
            try_input
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
