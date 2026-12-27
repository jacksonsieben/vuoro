use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use vuoro_core::inputs::{input_name, parse_input};
use vuoro_core::{Config, Engine, monitor, usb};

/// vuoro: a digital KVM. Moves your monitors between computers over DDC/CI
/// when your KVM moves the USB devices. Without a command, opens the app.
#[derive(Parser)]
#[command(name = "vuoro", version)]
pub struct Cli {
    /// Config file (default: the platform config dir, or $VUORO_CONFIG).
    #[arg(long, global = true)]
    pub config: Option<PathBuf>,
    /// Start in the tray without opening the window (used at login).
    #[arg(long)]
    pub hidden: bool,
    #[command(subcommand)]
    pub cmd: Option<Cmd>,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Watch the triggers and switch monitors (the daemon).
    Run,
    /// List monitors, whether they answer DDC/CI, and their current input.
    Monitors {
        /// Also read each monitor's advertised inputs (slow).
        #[arg(long)]
        caps: bool,
    },
    /// List connected USB devices, to pick triggers from.
    Usb,
    /// Switch a monitor now: `vuoro switch <key-or-name> hdmi1`.
    Switch { monitor: String, input: String },
    /// Show whether the triggers are here or away right now.
    Status,
    /// Print the config file's path.
    ConfigPath,
}

/// Log to stderr; `RUST_LOG` overrides the level.
pub fn init_logging() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with_target(false)
        .init();
}

/// Run one CLI command.
pub fn run(cmd: Cmd, config: Option<PathBuf>) -> Result<()> {
    let path = config.unwrap_or_else(Config::default_path);

    match cmd {
        Cmd::Run => Engine::new(path, |_| {})?.run(),
        Cmd::Monitors { caps } => {
            for m in monitor::list(caps) {
                let state = match m.current_input {
                    Some(i) => format!("DDC ✓  on {}", input_name(i)),
                    None => "DDC ✗".to_string(),
                };
                println!(
                    "{}  {state}\n    key: {}\n    at:  {}",
                    m.name, m.key, m.location
                );
                if !m.advertised_inputs.is_empty() {
                    let names: Vec<_> =
                        m.advertised_inputs.iter().map(|i| input_name(*i)).collect();
                    println!("    advertises: {}", names.join(", "));
                }
            }
            Ok(())
        }
        Cmd::Usb => {
            for d in usb::list()? {
                println!("{:04x}:{:04x}  {}", d.vendor_id, d.product_id, d.label());
            }
            Ok(())
        }
        Cmd::Switch {
            monitor: wanted,
            input,
        } => {
            let input = parse_input(&input).with_context(|| format!("unknown input {input:?}"))?;
            let wanted_l = wanted.to_lowercase();
            let all = monitor::list(false);
            let Some(m) = all.iter().find(|m| m.key == wanted).or_else(|| {
                all.iter().find(|m| {
                    m.key.to_lowercase().contains(&wanted_l)
                        || m.name.to_lowercase().contains(&wanted_l)
                })
            }) else {
                bail!("no monitor matches {wanted:?}; see `vuoro monitors`");
            };
            match monitor::Monitors::new().switch(&m.key, input, true)? {
                Some(now) if now == input => println!("{} → {}", m.name, input_name(input)),
                Some(now) => println!("{} still shows {}", m.name, input_name(now)),
                None => println!(
                    "{} → {} (sent; it no longer answers on this cable)",
                    m.name,
                    input_name(input)
                ),
            }
            Ok(())
        }
        Cmd::Status => {
            let cfg = Config::load(&path)?;
            match vuoro_core::engine::presence(&cfg, &usb::list()?) {
                Some(p) => println!("{p:?}"),
                None => println!("no triggers configured in {}", path.display()),
            }
            Ok(())
        }
        Cmd::ConfigPath => {
            println!("{}", path.display());
            Ok(())
        }
    }
}
