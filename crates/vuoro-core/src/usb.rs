//! USB devices: listing them, and waiting for the bus to change.

use std::sync::mpsc::Sender;

use anyhow::Result;
use futures_lite::StreamExt;
use nusb::MaybeFuture;
use serde::Serialize;

use crate::config::Trigger;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct UsbDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub serial: Option<String>,
}

impl UsbDevice {
    /// A readable name: product string, else vendor:product.
    pub fn label(&self) -> String {
        match (&self.manufacturer, &self.product) {
            (Some(m), Some(p)) if !p.starts_with(m.as_str()) => format!("{m} {p}"),
            (_, Some(p)) => p.clone(),
            _ => format!("{:04x}:{:04x}", self.vendor_id, self.product_id),
        }
    }

    pub fn matches(&self, trigger: &Trigger) -> bool {
        match trigger {
            Trigger::Usb {
                vendor_id,
                product_id,
                serial,
                ..
            } => {
                self.vendor_id == *vendor_id
                    && self.product_id == *product_id
                    && serial
                        .as_ref()
                        .is_none_or(|s| self.serial.as_ref() == Some(s))
            }
        }
    }
}

/// Every USB device connected right now, hubs and root hubs left out.
pub fn list() -> Result<Vec<UsbDevice>> {
    let mut out: Vec<UsbDevice> = nusb::list_devices()
        .wait()?
        .filter(|d| d.class() != 0x09)
        .map(|d| UsbDevice {
            vendor_id: d.vendor_id(),
            product_id: d.product_id(),
            manufacturer: d.manufacturer_string().map(str::to_owned),
            product: d.product_string().map(str::to_owned),
            serial: d.serial_number().map(str::to_owned),
        })
        .collect();
    out.sort_by_key(|d| (d.vendor_id, d.product_id));
    out.dedup();
    Ok(out)
}

/// Send `()` on `tx` whenever a USB device is connected or disconnected.
/// Blocks; run it on its own thread. Returns when `tx`'s receiver is gone.
pub fn watch(tx: Sender<()>) -> Result<()> {
    let mut events = nusb::watch_devices()?;
    futures_lite::future::block_on(async {
        while events.next().await.is_some() {
            if tx.send(()).is_err() {
                break;
            }
        }
    });
    Ok(())
}
