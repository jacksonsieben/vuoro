//! The config file: which USB devices are the triggers, and for each monitor
//! which input to show while they are here and while they are away.
//!
//! ```toml
//! trigger_mode = "any"
//!
//! [[triggers]]
//! kind = "usb"
//! name = "Logi Bolt receiver"
//! vendor_id = 0x046d
//! product_id = 0xc548
//!
//! [[monitors]]
//! id = "AUS:XG27AQDMGR:TCLMTF153003"
//! name = "ASUS XG27AQDMG"
//! enabled = true
//! here = 0x0f   # DisplayPort 1 while the triggers are connected
//! away = 0x11   # HDMI 1 once they leave
//! ```

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Whether every trigger or any one of them must be present to count as
    /// "here".
    pub trigger_mode: TriggerMode,
    /// How long the USB bus must stay quiet before vuoro acts; a KVM switch
    /// drops and adds several devices in a burst.
    pub debounce_ms: u64,
    /// Read the input back after switching, and retry once if the monitor
    /// did not take it.
    pub verify: bool,
    /// The app installs updates by itself (the CLI ignores this).
    pub auto_update: bool,
    pub triggers: Vec<Trigger>,
    pub monitors: Vec<MonitorRule>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            trigger_mode: TriggerMode::Any,
            debounce_ms: 400,
            verify: true,
            auto_update: true,
            triggers: Vec::new(),
            monitors: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum TriggerMode {
    #[default]
    Any,
    All,
}

/// Something whose presence means "this computer has the desk".
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Trigger {
    Usb {
        #[serde(default)]
        name: String,
        vendor_id: u16,
        product_id: u16,
        /// Only match the device with this serial, for two identical ones.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        serial: Option<String>,
    },
}

/// What one monitor does when the triggers come and go.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MonitorRule {
    /// The monitor's stable key, see [`crate::monitor::MonitorInfo::key`].
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Input to select while the triggers are here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub here: Option<u16>,
    /// Input to select once they leave.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away: Option<u16>,
}

fn yes() -> bool {
    true
}

impl Config {
    /// The platform's config location, e.g. `~/.config/vuoro/config.toml`.
    pub fn default_path() -> PathBuf {
        if let Ok(p) = std::env::var("VUORO_CONFIG") {
            return PathBuf::from(p);
        }
        directories::ProjectDirs::from("", "", "vuoro")
            .map(|d| d.config_dir().join("config.toml"))
            .unwrap_or_else(|| PathBuf::from("vuoro.toml"))
    }

    /// Load the config, or the default one if the file does not exist yet.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(s) => toml::from_str(&s).with_context(|| format!("parsing {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Write the config atomically, so a running daemon never reads half a file.
    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, self.to_toml()?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

impl Config {
    /// TOML with USB ids and inputs written in hex, the way they are printed
    /// everywhere else, and each input named in a comment.
    pub fn to_toml(&self) -> Result<String> {
        let plain = toml::to_string_pretty(self)?;
        let mut out = String::with_capacity(plain.len() + 128);
        for line in plain.lines() {
            let mut done = false;
            if let Some((key, value)) = line.split_once(" = ")
                && let Ok(n) = value.parse::<u16>()
            {
                match key {
                    "vendor_id" | "product_id" => {
                        out.push_str(&format!("{key} = 0x{n:04x}"));
                        done = true;
                    }
                    "here" | "away" => {
                        out.push_str(&format!(
                            "{key} = 0x{n:02x}  # {}",
                            crate::inputs::input_name(n)
                        ));
                        done = true;
                    }
                    _ => {}
                }
            }
            if !done {
                out.push_str(line);
            }
            out.push('\n');
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let cfg = Config {
            triggers: vec![Trigger::Usb {
                name: "Bolt".into(),
                vendor_id: 0x046d,
                product_id: 0xc548,
                serial: None,
            }],
            monitors: vec![MonitorRule {
                id: "AUS:XG27AQDMGR:1".into(),
                name: "ASUS".into(),
                enabled: true,
                here: Some(0x0f),
                away: Some(0x11),
            }],
            ..Config::default()
        };
        let s = cfg.to_toml().unwrap();
        assert!(s.contains("vendor_id = 0x046d"), "{s}");
        assert!(s.contains("away = 0x11  # HDMI 1"), "{s}");
        assert_eq!(toml::from_str::<Config>(&s).unwrap(), cfg);
    }

    #[test]
    fn accepts_hex_literals() {
        let cfg: Config = toml::from_str(
            "[[triggers]]\nkind = \"usb\"\nvendor_id = 0x046d\nproduct_id = 0xc548\n",
        )
        .unwrap();
        assert!(matches!(
            cfg.triggers[0],
            Trigger::Usb {
                vendor_id: 0x046d,
                ..
            }
        ));
    }
}
