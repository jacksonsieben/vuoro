//! First-run checks: can this user talk DDC/CI to monitors, and if not,
//! fix it with one password prompt.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct SystemCheck {
    pub os: &'static str,
    /// "ok", "no_module" (Linux: i2c-dev not loaded), "no_access" (Linux:
    /// /dev/i2c-* not readable), or "unknown".
    pub ddc_access: &'static str,
    /// A sentence for the user.
    pub detail: String,
    /// vuoro can fix it itself.
    pub can_fix: bool,
}

#[cfg(target_os = "linux")]
pub fn check() -> SystemCheck {
    use std::fs::OpenOptions;

    let buses: Vec<_> = std::fs::read_dir("/dev")
        .map(|d| {
            d.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("i2c-"))
                })
                .collect()
        })
        .unwrap_or_default();
    let (ddc_access, detail) = if buses.is_empty() {
        (
            "no_module",
            "The i2c-dev kernel module is not loaded, so monitors can't be reached.".to_string(),
        )
    } else if buses
        .iter()
        .any(|p| OpenOptions::new().read(true).write(true).open(p).is_ok())
    {
        ("ok", format!("{} i2c buses reachable.", buses.len()))
    } else {
        (
            "no_access",
            "Your user can't open /dev/i2c-*, so monitors can't be reached.".to_string(),
        )
    };
    SystemCheck {
        os: "linux",
        ddc_access,
        detail,
        can_fix: ddc_access != "ok" && which("pkexec"),
    }
}

#[cfg(not(target_os = "linux"))]
pub fn check() -> SystemCheck {
    SystemCheck {
        os: std::env::consts::OS,
        ddc_access: "ok",
        detail: "No setup needed on this system.".into(),
        can_fix: false,
    }
}

/// Load i2c-dev now and at boot, and give the logged-in user access to
/// /dev/i2c-* through logind's `uaccess` tag, which applies at once with no
/// group change or re-login. One polkit password prompt.
#[cfg(target_os = "linux")]
pub fn fix_ddc_access() -> anyhow::Result<SystemCheck> {
    const SCRIPT: &str = r#"set -e
modprobe i2c-dev
echo i2c-dev > /etc/modules-load.d/vuoro-i2c.conf
echo 'KERNEL=="i2c-[0-9]*", SUBSYSTEM=="i2c-dev", TAG+="uaccess"' > /etc/udev/rules.d/60-vuoro-i2c.rules
udevadm control --reload
udevadm trigger --subsystem-match=i2c-dev --action=change
udevadm settle
"#;
    let status = std::process::Command::new("pkexec")
        .args(["sh", "-c", SCRIPT])
        .status()?;
    if !status.success() {
        anyhow::bail!("the fix was cancelled or failed ({status})");
    }
    Ok(check())
}

#[cfg(not(target_os = "linux"))]
pub fn fix_ddc_access() -> anyhow::Result<SystemCheck> {
    Ok(check())
}

#[cfg(target_os = "linux")]
fn which(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
}
