//! The daemon loop: wait for the USB bus to settle, decide whether the
//! triggers are here or away, and switch monitors when that changes.

use std::path::PathBuf;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;
use tracing::{debug, info, warn};

use crate::config::{Config, TriggerMode};
use crate::inputs::input_name;
use crate::{monitor, usb};

/// Where the desk is: with this computer, or with the other one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Here,
    Away,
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

/// Switch every enabled monitor to its input for `p`. Errors are logged, not
/// returned, so one unreachable monitor does not stop the others.
pub fn apply(config: &Config, monitors: &mut monitor::Monitors, p: Presence) {
    for rule in config.monitors.iter().filter(|m| m.enabled) {
        let Some(input) = (match p {
            Presence::Here => rule.here,
            Presence::Away => rule.away,
        }) else {
            continue;
        };
        let label = if rule.name.is_empty() {
            &rule.id
        } else {
            &rule.name
        };
        match monitors.switch(&rule.id, input, config.verify) {
            Ok(Some(now)) if now != input => warn!(
                "{label}: asked for {} but it shows {}",
                input_name(input),
                input_name(now)
            ),
            Ok(_) => info!("{label} → {}", input_name(input)),
            Err(e) => warn!("{label}: {e:#}"),
        }
    }
}

pub struct Engine {
    path: PathBuf,
    config: Config,
    mtime: Option<SystemTime>,
    last: Option<Presence>,
    monitors: monitor::Monitors,
}

impl Engine {
    pub fn new(path: PathBuf) -> Result<Self> {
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
        })
    }

    /// Re-read the config if the file changed (the settings app saved it).
    fn reload_if_changed(&mut self) {
        let m = mtime(&self.path);
        if m == self.mtime {
            return;
        }
        self.mtime = m;
        match Config::load(&self.path) {
            Ok(c) => {
                info!("config reloaded");
                self.config = c;
                // Re-evaluate against the new triggers without acting on
                // the current state: saving settings must not flip screens.
                self.last = None;
            }
            Err(e) => warn!("keeping the old config: {e:#}"),
        }
    }

    /// Look at the bus now and switch if presence changed. The first call
    /// only records the state, so starting the daemon never flips a screen.
    fn evaluate(&mut self) {
        let devices = match usb::list() {
            Ok(d) => d,
            Err(e) => return warn!("listing USB devices: {e:#}"),
        };
        let Some(p) = presence(&self.config, &devices) else {
            return debug!("no triggers configured");
        };
        match self.last {
            None => info!(
                "triggers are {}",
                if p == Presence::Here { "here" } else { "away" }
            ),
            Some(prev) if prev != p => {
                info!(
                    "triggers went {}",
                    if p == Presence::Here { "here" } else { "away" }
                );
                apply(&self.config, &mut self.monitors, p);
            }
            Some(_) => {}
        }
        self.last = Some(p);
    }

    /// Run forever.
    pub fn run(mut self) -> Result<()> {
        info!("config: {}", self.path.display());
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("usb-watch".into())
            .spawn(move || {
                if let Err(e) = usb::watch(tx) {
                    warn!("USB hotplug watch stopped: {e:#}");
                }
            })?;
        self.evaluate();
        // Debounce: act once the bus has been quiet for `debounce_ms`.
        let mut pending: Option<Instant> = None;
        loop {
            let wait = match pending {
                Some(t) => (t + Duration::from_millis(self.config.debounce_ms))
                    .saturating_duration_since(Instant::now()),
                None => Duration::from_secs(2),
            };
            match rx.recv_timeout(wait) {
                Ok(()) => pending = Some(Instant::now()),
                Err(RecvTimeoutError::Timeout) => {
                    if pending.take().is_some() {
                        self.evaluate();
                    }
                    self.reload_if_changed();
                    if self.last.is_none() {
                        self.evaluate();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    anyhow::bail!("USB hotplug watch ended")
                }
            }
        }
    }
}

fn mtime(p: &std::path::Path) -> Option<SystemTime> {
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

    fn cfg(mode: TriggerMode) -> Config {
        Config {
            trigger_mode: mode,
            triggers: vec![
                Trigger::Usb {
                    name: String::new(),
                    vendor_id: 1,
                    product_id: 1,
                    serial: None,
                },
                Trigger::Usb {
                    name: String::new(),
                    vendor_id: 2,
                    product_id: 2,
                    serial: None,
                },
            ],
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
}
