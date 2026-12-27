//! vuoro: a digital KVM.
//!
//! A KVM switch moves your keyboard and mouse between computers; vuoro watches
//! those USB devices come and go and moves each monitor to the matching input
//! over DDC/CI, so the video never has to pass through the KVM.

pub mod config;
pub mod engine;
pub mod inputs;
pub mod monitor;
pub mod usb;

pub use config::{Config, MonitorRule, Trigger, TriggerMode};
pub use engine::Engine;
pub use monitor::MonitorInfo;
pub use usb::UsbDevice;
