//! Updates from GitHub releases, signed with the vuoro key: check at start
//! and every few hours; with `auto_update` on, install and restart at once.

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::utils::config::BundleType;
use tauri::utils::platform::bundle_type;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;
use tracing::{info, warn};
use vuoro_core::Config;

const FIRST_CHECK: Duration = Duration::from_secs(20);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Debug, Clone, Default, Serialize)]
pub struct UpdateStatus {
    pub current: String,
    /// This copy can update itself (an installed package, not a dev build
    /// or a binary copied around).
    pub supported: bool,
    /// Why it can't, for the window.
    pub unsupported_reason: Option<String>,
    /// A newer version waiting to be installed.
    pub available: Option<String>,
    pub checking: bool,
    pub installing: bool,
    pub error: Option<String>,
    /// RFC 3339 time of the last successful check.
    pub last_checked: Option<String>,
}

#[derive(Default)]
pub struct Updates(pub Mutex<UpdateStatus>);

/// Whether this process runs from something the updater knows how to
/// replace. The bundler stamps the bundle type into the binary it packs, and
/// also into `target/release/vuoro`, so check where we actually run from.
fn supported() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    match bundle_type() {
        Some(BundleType::AppImage) if std::env::var_os("APPIMAGE").is_some() => Ok(()),
        Some(BundleType::Deb | BundleType::Rpm) if exe.starts_with("/usr/") => Ok(()),
        Some(BundleType::Nsis | BundleType::Msi | BundleType::App) => Ok(()),
        _ if cfg!(target_os = "linux") => Err(
            "This copy wasn't installed from a release package, so it can't update itself.".into(),
        ),
        _ => Err("Updates aren't available for this build.".into()),
    }
}

pub fn init(app: &AppHandle) {
    let mut s = app.state::<Updates>().0.lock().unwrap().clone();
    s.current = app.package_info().version.to_string();
    match supported() {
        Ok(()) => s.supported = true,
        Err(why) => s.unsupported_reason = Some(why),
    }
    let supported = s.supported;
    *app.state::<Updates>().0.lock().unwrap() = s;
    publish(app);
    if !supported {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio_sleep(FIRST_CHECK).await;
        loop {
            check(&app, auto_update()).await;
            tokio_sleep(EVERY).await;
        }
    });
}

async fn tokio_sleep(d: Duration) {
    // tauri's async runtime is tokio; avoid a direct tokio dependency.
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(d)).await;
}

fn auto_update() -> bool {
    Config::load(&Config::default_path())
        .map(|c| c.auto_update)
        .unwrap_or(true)
}

fn update_state(app: &AppHandle, f: impl FnOnce(&mut UpdateStatus)) {
    f(&mut app.state::<Updates>().0.lock().unwrap());
    publish(app);
}

pub fn status(app: &AppHandle) -> UpdateStatus {
    app.state::<Updates>().0.lock().unwrap().clone()
}

fn publish(app: &AppHandle) {
    let s = status(app);
    crate::set_update_menu(app, &s);
    let _ = app.emit("update", s);
}

/// Look for an update; with `install`, install it and restart.
pub async fn check(app: &AppHandle, install: bool) {
    if !status(app).supported || status(app).checking || status(app).installing {
        return;
    }
    update_state(app, |s| {
        s.checking = true;
        s.error = None;
    });
    let found = match app.updater() {
        Ok(u) => u.check().await.map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    match found {
        Ok(Some(update)) => {
            info!("update available: {}", update.version);
            let version = update.version.clone();
            update_state(app, |s| {
                s.checking = false;
                s.available = Some(version);
                s.last_checked = Some(now.to_string());
            });
            if install {
                install_update(app, update, true).await;
            }
        }
        Ok(None) => update_state(app, |s| {
            s.checking = false;
            s.available = None;
            s.last_checked = Some(now.to_string());
        }),
        Err(e) => {
            warn!("update check failed: {e}");
            update_state(app, |s| {
                s.checking = false;
                s.error = Some(e);
            });
        }
    }
}

/// Install the available update now (check first if needed) and restart.
pub async fn install_now(app: &AppHandle) {
    if !status(app).supported || status(app).installing {
        return;
    }
    match app.updater().map(|u| async move { u.check().await }) {
        Ok(fut) => match fut.await {
            Ok(Some(update)) => install_update(app, update, false).await,
            Ok(None) => update_state(app, |s| s.available = None),
            Err(e) => update_state(app, |s| s.error = Some(e.to_string())),
        },
        Err(e) => update_state(app, |s| s.error = Some(e.to_string())),
    }
}

/// `quiet` (an automatic update) restarts into the tray only; a restart the
/// user asked for opens the window again.
async fn install_update(app: &AppHandle, update: tauri_plugin_updater::Update, quiet: bool) {
    update_state(app, |s| s.installing = true);
    info!("installing {}", update.version);
    match update.download_and_install(|_, _| {}, || {}).await {
        Ok(()) => {
            info!("update installed, restarting");
            restart(app, quiet);
        }
        Err(e) => {
            warn!("update failed: {e}");
            update_state(app, |s| {
                s.installing = false;
                s.error = Some(e.to_string());
            });
        }
    }
}

/// Start the new version and exit. Unlike `AppHandle::restart`, this can pass
/// `--hidden`, and it doesn't hand an AppImage's environment to the next
/// AppImage: that points at the old image's mount (/tmp/.mount_*), which then
/// can't be unmounted, so every update would leave the old one running.
fn restart(app: &AppHandle, hidden: bool) -> ! {
    let exe = tauri::process::current_binary(&app.env());
    let mut cmd = match &exe {
        Ok(exe) => std::process::Command::new(exe),
        Err(e) => {
            warn!("can't find the new binary ({e}), using tauri's restart");
            app.restart();
        }
    };
    if hidden {
        cmd.arg("--hidden");
    }
    if let Some(dir) = std::env::var_os("APPDIR") {
        clean_appimage_env(&mut cmd, &dir.to_string_lossy());
    }
    app.cleanup_before_exit();
    match cmd.spawn() {
        Ok(_) => std::process::exit(0),
        Err(e) => {
            warn!("restart failed ({e}), using tauri's restart");
            app.restart();
        }
    }
}

/// Drop what the AppImage runtime added: its own variables, and every
/// path-list entry inside an AppImage mount. The new AppImage adds its own.
fn clean_appimage_env(cmd: &mut std::process::Command, appdir: &str) {
    for var in ["APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
        cmd.env_remove(var);
    }
    let mounted = |p: &str| p.starts_with(appdir) || p.contains("/.mount_");
    for (key, value) in std::env::vars_os() {
        let (Some(key), Some(value)) = (key.to_str(), value.to_str()) else {
            continue;
        };
        if !value.contains("/.mount_") && !value.starts_with(appdir) {
            continue;
        }
        let kept: Vec<&str> = value
            .split(':')
            .filter(|p| !p.is_empty() && !mounted(p))
            .collect();
        if kept.is_empty() {
            cmd.env_remove(key);
        } else {
            cmd.env(key, kept.join(":"));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        cmd.current_dir(home);
    }
}
