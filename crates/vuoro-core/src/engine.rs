//! The daemon loop: wait for the USB bus to settle, decide whether the
//! triggers are here or away, and switch monitors when that changes.
//!
//! It runs on its own thread. The tray app talks to it through an
//! [`EngineHandle`] and hears back through [`Event`]s; the CLI just logs.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tracing::{debug, info, warn};

use crate::config::{Config, TriggerMode};
use crate::inputs::input_name;
use crate::{monitor, usb};

/// Where the desk is: with this computer, or with the other one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Presence {
    Here,
    Away,
}

impl Presence {
    pub fn as_str(self) -> &'static str {
        match self {
            Presence::Here => "here",
            Presence::Away => "away",
        }
    }
}

/// What the engine reports as it works.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// Presence now; `None` when no triggers are configured.
    Presence {
        presence: Option<Presence>,
    },
    /// A monitor was switched (or tried to be).
    Switched {
        monitor: String,
        input: u16,
        ok: bool,
        message: String,
    },
    ConfigReloaded,
    Paused {
        paused: bool,
    },
}

/// Something to tell a running engine.
#[derive(Debug, Clone)]
pub enum Command {
    /// Switch every monitor to its input for this side now, whatever the
    /// triggers say.
    Apply(Presence),
    /// Look for monitors again (one was plugged in).
    Rescan,
    /// Send the monitors the engine holds, without enumerating again, which
    /// would take seconds; `caps` adds the advertised inputs (cached).
    ListMonitors {
        caps: bool,
        reply: Sender<Vec<monitor::MonitorInfo>>,
    },
    Stop,
}

enum Msg {
    Usb,
    Cmd(Command),
}

/// Decide presence from the devices connected now.
pub fn presence(config: &Config, devices: &[usb::UsbDevice]) -> Option<Presence> {
    if config.triggers.is_empty() {
        return None;
    }
    let present = |t| devices.iter().any(|d| d.matches(t));
    let here = match config.trigger_mode {
        TriggerMode::Any => config.triggers.iter().any(present),
        TriggerMode::All => config.triggers.iter().all(present),
    };
    Some(if here { Presence::Here } else { Presence::Away })
}

/// Switch every enabled monitor to its input for `p`. One unreachable
/// monitor does not stop the others; each outcome goes to `emit`.
pub fn apply(config: &Config, monitors: &mut monitor::Monitors, p: Presence, emit: &dyn Fn(Event)) {
    for rule in config.monitors.iter().filter(|m| m.enabled) {
        let Some(input) = (match p {
            Presence::Here => rule.here,
            Presence::Away => rule.away,
        }) else {
            continue;
        };
        let label = if rule.name.is_empty() {
            rule.id.clone()
        } else {
            rule.name.clone()
        };
        let (ok, message) = match monitors.switch(&rule.id, input, config.verify) {
            Ok(Some(now)) if now != input => (
                false,
                format!(
                    "asked for {} but it shows {}",
                    input_name(input),
                    input_name(now)
                ),
            ),
            Ok(_) => (true, format!("→ {}", input_name(input))),
            Err(e) => (false, format!("{e:#}")),
        };
        if ok {
            info!("{label} {message}");
        } else {
            warn!("{label}: {message}");
        }
        emit(Event::Switched {
            monitor: label,
            input,
            ok,
            message,
        });
    }
}

/// Talk to an engine running on its own thread.
#[derive(Clone)]
pub struct EngineHandle {
    tx: Sender<Msg>,
    paused: Arc<AtomicBool>,
}

impl EngineHandle {
    pub fn send(&self, c: Command) {
        let _ = self.tx.send(Msg::Cmd(c));
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// While paused the engine keeps watching but switches nothing.
    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Relaxed);
    }
}

pub struct Engine {
    path: PathBuf,
    config: Config,
    mtime: Option<SystemTime>,
    last: Option<Presence>,
    monitors: monitor::Monitors,
    paused: Arc<AtomicBool>,
    emit: Box<dyn Fn(Event) + Send>,
    _lock: File,
}

impl Engine {
    /// Load the config and find the monitors. Fails if another vuoro engine
    /// already runs for this user, so a tray app and a `vuoro run` service
    /// never fight over the screens.
    pub fn new(path: PathBuf, emit: impl Fn(Event) + Send + 'static) -> Result<Self> {
        let lock = take_lock(&path)?;
        let config = Config::load(&path)?;
        let mtime = mtime(&path);
        info!("looking for monitors");
        let monitors = monitor::Monitors::new();
        Ok(Self {
            path,
            config,
            mtime,
            last: None,
            monitors,
            paused: Arc::new(AtomicBool::new(false)),
            emit: Box::new(emit),
            _lock: lock,
        })
    }

    /// Create and run an engine on a new thread; returns once it has found
    /// the monitors (or failed to start), with the handle to control it.
    ///
    /// The engine is built on its own thread because monitor handles are not
    /// `Send` on Windows and macOS.
    pub fn spawn(
        path: PathBuf,
        emit: impl Fn(Event) + Send + 'static,
    ) -> Result<(EngineHandle, JoinHandle<Result<()>>)> {
        let (tx, rx) = channel();
        let paused = Arc::new(AtomicBool::new(false));
        let handle = EngineHandle {
            tx: tx.clone(),
            paused: paused.clone(),
        };
        let (ready_tx, ready_rx) = sync_channel::<Result<(), String>>(1);
        let join = std::thread::Builder::new()
            .name("vuoro-engine".into())
            .spawn(move || {
                let mut engine = match Engine::new(path, emit) {
                    Ok(e) => e,
                    Err(e) => {
                        let msg = format!("{e:#}");
                        let _ = ready_tx.send(Err(msg.clone()));
                        bail!(msg);
                    }
                };
                engine.paused = paused;
                let _ = ready_tx.send(Ok(()));
                engine.run_with(tx, rx)
            })?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok((handle, join)),
            Ok(Err(msg)) => bail!(msg),
            Err(_) => bail!("the engine thread died while starting"),
        }
    }

    /// Run on this thread forever (the CLI daemon).
    pub fn run(self) -> Result<()> {
        let (tx, rx) = channel();
        self.run_with(tx, rx)
    }

    fn run_with(mut self, tx: Sender<Msg>, rx: Receiver<Msg>) -> Result<()> {
        info!("config: {}", self.path.display());
        std::thread::Builder::new()
            .name("usb-watch".into())
            .spawn(move || {
                if let Err(e) = usb::watch(|| tx.send(Msg::Usb).is_ok()) {
                    warn!("USB hotplug watch stopped: {e:#}");
                }
            })?;
        self.evaluate();
        let mut was_paused = false;
        // Debounce: act once the bus has been quiet for `debounce_ms`.
        let mut pending: Option<Instant> = None;
        loop {
            let wait = match pending {
                Some(t) => (t + Duration::from_millis(self.config.debounce_ms))
                    .saturating_duration_since(Instant::now()),
                None => Duration::from_secs(2),
            };
            match rx.recv_timeout(wait) {
                Ok(Msg::Usb) => pending = Some(Instant::now()),
                Ok(Msg::Cmd(Command::Apply(p))) => {
                    info!("switching to {} by hand", p.as_str());
                    apply(&self.config, &mut self.monitors, p, &*self.emit);
                }
                Ok(Msg::Cmd(Command::Rescan)) => self.monitors.refresh(),
                Ok(Msg::Cmd(Command::ListMonitors { caps, reply })) => {
                    let _ = reply.send(self.monitors.infos(caps));
                }
                Ok(Msg::Cmd(Command::Stop)) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {
                    if pending.take().is_some() {
                        self.evaluate();
                    }
                    self.reload_if_changed();
                    if self.last.is_none() {
                        self.evaluate();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => bail!("USB hotplug watch ended"),
            }
            let paused = self.paused.load(Ordering::Relaxed);
            if paused != was_paused {
                was_paused = paused;
                info!("{}", if paused { "paused" } else { "resumed" });
                (self.emit)(Event::Paused { paused });
            }
        }
    }

    /// Re-read the config if the file changed (the settings window saved it).
    fn reload_if_changed(&mut self) {
        let m = mtime(&self.path);
        if m == self.mtime {
            return;
        }
        self.mtime = m;
        match Config::load(&self.path) {
            Ok(c) => {
                info!("config reloaded");
                let new_monitors = c.monitors.iter().any(|r| !self.monitors.has(&r.id));
                self.config = c;
                if new_monitors {
                    self.monitors.refresh();
                }
                // Re-evaluate against the new triggers without acting on
                // the current state: saving settings must not flip screens.
                self.last = None;
                (self.emit)(Event::ConfigReloaded);
            }
            Err(e) => warn!("keeping the old config: {e:#}"),
        }
    }

    /// Look at the bus now and switch if presence changed. The first call
    /// only records the state, so starting the engine never flips a screen.
    fn evaluate(&mut self) {
        let devices = match usb::list() {
            Ok(d) => d,
            Err(e) => return warn!("listing USB devices: {e:#}"),
        };
        let p = presence(&self.config, &devices);
        let changed = p != self.last;
        match (self.last, p) {
            (_, None) => debug!("no triggers configured"),
            (None, Some(p)) => info!("triggers are {}", p.as_str()),
            (Some(prev), Some(p)) if prev != p => {
                info!("triggers went {}", p.as_str());
                if self.paused.load(Ordering::Relaxed) {
                    info!("paused, not switching");
                } else {
                    apply(&self.config, &mut self.monitors, p, &*self.emit);
                }
            }
            _ => {}
        }
        self.last = p;
        if changed {
            (self.emit)(Event::Presence { presence: p });
        }
    }
}

#[cfg(not(test))]
const LOCK_WAIT: Duration = Duration::from_secs(5);
#[cfg(test)]
const LOCK_WAIT: Duration = Duration::from_millis(300);

/// An exclusive lock next to the config file, held for the engine's life.
fn take_lock(config: &Path) -> Result<File> {
    let path = config.with_file_name("engine.lock");
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let f = File::create(&path).with_context(|| format!("creating {}", path.display()))?;
    // Wait a little: after an update the old process may still be exiting.
    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        match f.try_lock() {
            Ok(()) => return Ok(f),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                bail!("another vuoro is already running (lock {})", path.display())
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
        }
    }
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Trigger;

    fn dev(v: u16, p: u16) -> usb::UsbDevice {
        usb::UsbDevice {
            vendor_id: v,
            product_id: p,
            manufacturer: None,
            product: None,
            serial: None,
        }
    }

    fn usb(v: u16, p: u16) -> Trigger {
        Trigger::Usb {
            name: String::new(),
            vendor_id: v,
            product_id: p,
            serial: None,
        }
    }

    fn cfg(mode: TriggerMode) -> Config {
        Config {
            trigger_mode: mode,
            triggers: vec![usb(1, 1), usb(2, 2)],
            ..Config::default()
        }
    }

    #[test]
    fn any_and_all() {
        let one = [dev(1, 1)];
        let both = [dev(1, 1), dev(2, 2)];
        assert_eq!(presence(&cfg(TriggerMode::Any), &one), Some(Presence::Here));
        assert_eq!(presence(&cfg(TriggerMode::All), &one), Some(Presence::Away));
        assert_eq!(
            presence(&cfg(TriggerMode::All), &both),
            Some(Presence::Here)
        );
        assert_eq!(presence(&cfg(TriggerMode::Any), &[]), Some(Presence::Away));
        assert_eq!(presence(&Config::default(), &one), None);
    }

    #[test]
    fn second_engine_is_refused() {
        let dir = std::env::temp_dir().join(format!("vuoro-lock-{}", std::process::id()));
        let cfg = dir.join("config.toml");
        let first = take_lock(&cfg).unwrap();
        assert!(take_lock(&cfg).is_err());
        drop(first);
        assert!(take_lock(&cfg).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }
}
