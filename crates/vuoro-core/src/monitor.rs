//! Monitors reachable over DDC/CI, and switching their input.

use std::collections::HashMap;
use std::thread::sleep;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use ddc_hi::{Ddc, Display};
use serde::Serialize;

use crate::inputs::VCP_INPUT_SOURCE;

#[derive(Debug, Clone, Serialize)]
pub struct MonitorInfo {
    /// Stable key across reboots and replugs: `MFG:Model:Serial` from the
    /// EDID, or the backend's own id when there is no EDID (Windows).
    pub key: String,
    /// A name to show.
    pub name: String,
    /// Backend and its id, e.g. `i2c-dev:/dev/i2c-9`; changes across replugs.
    pub location: String,
    /// The monitor answered a read of the input source feature, so vuoro can
    /// switch it.
    pub ddc: bool,
    /// Input source it is showing now, if it answered.
    pub current_input: Option<u16>,
    /// Inputs listed in its capabilities string. Often wrong; a hint only.
    pub advertised_inputs: Vec<u16>,
}

fn key_and_name(d: &Display) -> (String, String) {
    let i = &d.info;
    let mfg = i.manufacturer_id.clone().unwrap_or_default();
    let model = i
        .model_name
        .clone()
        .or_else(|| i.model_id.map(|m| format!("{m:04x}")))
        .unwrap_or_default();
    let serial = i
        .serial_number
        .clone()
        .or_else(|| i.serial.filter(|s| *s != 0).map(|s| s.to_string()))
        .unwrap_or_default();
    if mfg.is_empty() && model.is_empty() {
        return (i.id.clone(), i.id.clone());
    }
    (
        format!("{mfg}:{model}:{serial}"),
        display_name(&mfg, &model),
    )
}

/// "ASUS XG27AQDMGR" from the EDID's three-letter vendor code, without
/// doubling a brand the model name already carries ("BenQ GW2480").
fn display_name(mfg: &str, model: &str) -> String {
    let brand = vendor_name(mfg).unwrap_or(mfg);
    if model.to_lowercase().starts_with(&brand.to_lowercase()) {
        return model.to_string();
    }
    format!("{brand} {model}").trim().to_string()
}

/// Brand for common PNP vendor codes in monitor EDIDs.
pub fn vendor_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "AAC" | "ACR" => "Acer",
        "AOC" => "AOC",
        "APP" => "Apple",
        "AUS" => "ASUS",
        "BNQ" => "BenQ",
        "DEL" => "Dell",
        "ENC" => "EIZO",
        "GBT" => "Gigabyte",
        "GSM" => "LG",
        "HPN" | "HWP" => "HP",
        "HKC" => "HKC",
        "IVM" => "iiyama",
        "LEN" => "Lenovo",
        "MSI" => "MSI",
        "NEC" => "NEC",
        "PHL" => "Philips",
        "SAM" | "SEC" => "Samsung",
        "SNY" => "Sony",
        "VSC" => "ViewSonic",
        _ => return None,
    })
}

/// Enumerate monitors and pair each with its key. The same monitor plugged in
/// twice (DP and HDMI) shows up twice; the second copy gets `#2` appended.
fn enumerate() -> Vec<(String, String, Display)> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    Display::enumerate()
        .into_iter()
        .map(|d| {
            let (key, name) = key_and_name(&d);
            let n = seen.entry(key.clone()).or_insert(0);
            *n += 1;
            let key = if *n > 1 { format!("{key}#{n}") } else { key };
            (key, name, d)
        })
        .collect()
}

/// Every monitor, with whether it can be switched over DDC/CI.
/// `with_capabilities` also reads the capabilities string, which takes up to
/// a second per monitor.
pub fn list(with_capabilities: bool) -> Vec<MonitorInfo> {
    Monitors::new().infos(with_capabilities)
}

fn info(key: &str, name: &str, d: &mut Display, advertised: Option<&Vec<u16>>) -> MonitorInfo {
    let current_input = read_input(d).ok();
    MonitorInfo {
        key: key.to_string(),
        name: name.to_string(),
        location: location(d),
        ddc: current_input.is_some(),
        current_input,
        advertised_inputs: advertised.cloned().unwrap_or_default(),
    }
}

/// The input values a monitor lists in its capabilities string.
fn advertised_inputs(d: &mut Display) -> Vec<u16> {
    d.handle
        .capabilities()
        .ok()
        .and_then(|c| {
            c.vcp_features
                .get(&VCP_INPUT_SOURCE)
                .map(|f| f.values.keys().map(|v| *v as u16).collect())
        })
        .unwrap_or_default()
}

fn read_input(d: &mut Display) -> Result<u16> {
    // Many monitors miss the first DDC transaction after idling; try twice.
    let mut last = None;
    for _ in 0..2 {
        match d.handle.get_vcp_feature(VCP_INPUT_SOURCE) {
            // Some monitors put a vendor bit in the high byte.
            Ok(v) => return Ok(v.value() & 0xff),
            Err(e) => last = Some(e),
        }
        sleep(Duration::from_millis(50));
    }
    Err(anyhow!("{}", last.unwrap()))
}

/// Monitors kept open between switches. Enumerating probes every i2c bus
/// and takes seconds on Linux, so the daemon does it once and again only
/// when a monitor stops answering or a key is missing.
#[derive(Default)]
pub struct Monitors {
    displays: Vec<(String, String, Display)>,
    /// Capabilities never change, and reading them takes up to a second per
    /// monitor: read once per key.
    caps: HashMap<String, Vec<u16>>,
}

impl Monitors {
    pub fn new() -> Self {
        Self {
            displays: enumerate(),
            caps: HashMap::new(),
        }
    }

    /// Every monitor with its current input. `with_capabilities` also reads
    /// (once, then from cache) the inputs each monitor advertises.
    pub fn infos(&mut self, with_capabilities: bool) -> Vec<MonitorInfo> {
        let mut out = Vec::with_capacity(self.displays.len());
        for (key, name, d) in self.displays.iter_mut() {
            let mut i = info(key, name, d, self.caps.get(key));
            if with_capabilities && i.ddc && !self.caps.contains_key(key) {
                let adv = advertised_inputs(d);
                i.advertised_inputs = adv.clone();
                self.caps.insert(key.clone(), adv);
            }
            out.push(i);
        }
        out
    }

    /// Whether a monitor with this key was found.
    pub fn has(&self, key: &str) -> bool {
        self.displays.iter().any(|(k, _, _)| k == key)
    }

    pub fn refresh(&mut self) {
        self.displays = enumerate();
    }

    /// Switch the monitor with `key` to `input`. With `verify`, read it back
    /// and retry once. Returns the input the monitor reports afterwards, if
    /// it answered.
    pub fn switch(&mut self, key: &str, input: u16, verify: bool) -> Result<Option<u16>> {
        match self.try_switch(key, input, verify) {
            Ok(v) => Ok(v),
            Err(e) => {
                tracing::debug!("{e:#}; re-enumerating and retrying");
                self.refresh();
                self.try_switch(key, input, verify)
            }
        }
    }

    /// The input the monitor with `key` shows now.
    pub fn current_input(&mut self, key: &str) -> Result<u16> {
        let d = self
            .displays
            .iter_mut()
            .find(|(k, _, _)| k == key)
            .map(|(_, _, d)| d)
            .ok_or_else(|| anyhow!("monitor {key} not found"))?;
        read_input(d)
    }

    fn try_switch(&mut self, key: &str, input: u16, verify: bool) -> Result<Option<u16>> {
        let d = self
            .displays
            .iter_mut()
            .find(|(k, _, _)| k == key)
            .map(|(_, _, d)| d)
            .ok_or_else(|| anyhow!("monitor {key} not found"))?;
        switch_display(d, key, input, verify)
    }
}

fn switch_display(d: &mut Display, key: &str, input: u16, verify: bool) -> Result<Option<u16>> {
    if read_input(d).ok() == Some(input) {
        return Ok(Some(input));
    }
    d.handle
        .set_vcp_feature(VCP_INPUT_SOURCE, input)
        .map_err(|e| anyhow!("{e}"))
        .with_context(|| format!("setting input 0x{input:02x} on {key}"))?;
    if !verify {
        return Ok(None);
    }
    // While it changes input the monitor stops answering; give it time.
    sleep(Duration::from_millis(1500));
    let now = read_input(d).ok();
    if now.is_some_and(|v| v != input) {
        d.handle
            .set_vcp_feature(VCP_INPUT_SOURCE, input)
            .map_err(|e| anyhow!("{e}"))?;
        sleep(Duration::from_millis(1500));
        return Ok(read_input(d).ok());
    }
    Ok(now)
}

/// Where a display is, readable: `/dev/i2c-9` rather than its device number.
fn location(d: &Display) -> String {
    #[cfg(target_os = "linux")]
    if d.info.backend == ddc_hi::Backend::I2cDevice
        && let Ok(rdev) = d.info.id.parse::<u64>()
    {
        let minor = (rdev & 0xff) | ((rdev >> 12) & !0xff);
        return format!("/dev/i2c-{minor}");
    }
    format!("{}:{}", d.info.backend, d.info.id)
}

#[cfg(test)]
mod tests {
    use super::display_name;

    #[test]
    fn names_monitors() {
        assert_eq!(display_name("AUS", "XG27AQDMGR"), "ASUS XG27AQDMGR");
        assert_eq!(display_name("BNQ", "BenQ GW2480"), "BenQ GW2480");
        assert_eq!(display_name("XYZ", "Thing"), "XYZ Thing");
    }
}
