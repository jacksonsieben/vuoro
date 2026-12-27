//! MCCS input source values (VCP feature 0x60).
//!
//! Monitors often advertise a wrong or partial list in their capabilities
//! string, so the UI offers this whole table and lets the user test.

/// VCP code of the input source feature.
pub const VCP_INPUT_SOURCE: u8 = 0x60;

/// The standard MCCS input values, in the order the UI lists them.
pub const KNOWN_INPUTS: &[(u16, &str)] = &[
    (0x0f, "DisplayPort 1"),
    (0x10, "DisplayPort 2"),
    (0x11, "HDMI 1"),
    (0x12, "HDMI 2"),
    (0x13, "HDMI 3"),
    (0x1b, "USB-C"),
    (0x03, "DVI 1"),
    (0x04, "DVI 2"),
    (0x01, "VGA 1"),
    (0x02, "VGA 2"),
];

/// A human name for an input value, falling back to its hex code.
pub fn input_name(value: u16) -> String {
    KNOWN_INPUTS
        .iter()
        .find(|(v, _)| *v == value)
        .map(|(_, n)| (*n).to_string())
        .unwrap_or_else(|| format!("Input 0x{value:02x}"))
}

/// Parse an input given as a name ("hdmi1", "DisplayPort 1", "usb-c") or a
/// number ("0x11", "17").
pub fn parse_input(s: &str) -> Option<u16> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return u16::from_str_radix(hex, 16).ok();
    }
    if let Ok(n) = t.parse::<u16>() {
        return Some(n);
    }
    let norm = |x: &str| {
        x.chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let wanted = norm(t).replace("displayport", "dp");
    KNOWN_INPUTS
        .iter()
        .find(|(_, n)| norm(n).replace("displayport", "dp") == wanted)
        .map(|(v, _)| *v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_names_and_numbers() {
        assert_eq!(parse_input("0x11"), Some(0x11));
        assert_eq!(parse_input("15"), Some(0x0f));
        assert_eq!(parse_input("hdmi1"), Some(0x11));
        assert_eq!(parse_input("DP 2"), Some(0x10));
        assert_eq!(parse_input("DisplayPort 1"), Some(0x0f));
        assert_eq!(parse_input("usb-c"), Some(0x1b));
        assert_eq!(parse_input("nope"), None);
    }

    #[test]
    fn names_unknown_values() {
        assert_eq!(input_name(0x11), "HDMI 1");
        assert_eq!(input_name(0x31), "Input 0x31");
    }
}
