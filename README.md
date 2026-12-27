# vuoro

**A digital KVM. Your monitors follow your keyboard.**

*Vuoro* is Finnish for "turn", as in *whose turn it is*.

A KVM switch is good at moving USB devices between computers and often bad at
video: grey static, lost EDID, purple lines, no high refresh rates. vuoro
keeps the video cables out of the KVM. Every computer plugs straight into the
monitors. Your KVM moves only the keyboard and mouse. vuoro watches those USB
devices and, when they come or go, moves each monitor to the right input over
**DDC/CI**.

It runs on **only one of the computers**. The other one, such as a locked-down
work laptop, needs nothing installed.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshot-dark.png">
    <img src="docs/screenshot-light.png" width="560" alt="The vuoro settings window: USB triggers, and per-monitor inputs for while the desk is here and when it is away">
  </picture>
</p>

## How it works

1. **Triggers.** Pick one or more USB devices that your KVM moves, such as a
   mouse receiver or a keyboard. While they are connected (any or all of
   them, you choose), this computer "has the desk".
2. **Per monitor.** For each monitor, pick the input to show **while here**
   (e.g. DisplayPort 1, this computer) and **when away** (e.g. HDMI 1, the
   other one). Monitors without DDC/CI are flagged, since vuoro can't switch
   them.
3. **The engine** waits for the USB bus to settle after a KVM switch, then
   sets VCP feature `0x60` (input source) on each monitor. It reads the input
   back to verify and retries once.

vuoro is one app that lives in the **tray**. The tray menu shows where the
desk is, switches by hand, pauses, and opens the settings window. Closing the
window frees the webview, so only the tray and the engine keep running. On
first run it checks that monitors are reachable and, on Linux, fixes i2c
access with one password prompt. **Open at login** is a switch in settings.

Starting the daemon or saving settings never flips a screen. Only a change in
the triggers does.

## Status

Early. It works on Linux today, as built and tested on Arch/Hyprland.
Windows and macOS are compiled in CI but not yet tested on hardware.

| | Linux | Windows | macOS |
|---|---|---|---|
| DDC/CI | `/dev/i2c-*` | WinAPI | IOKit ([ddc-hi]) |
| USB hotplug | ✓ | ✓ | ✓ ([nusb]) |
| Tested on hardware | ✓ | – | – |

## Install

**Linux and macOS**

```sh
curl -fsSL https://raw.githubusercontent.com/jacksonsieben/vuoro/main/install.sh | sh
```

**Windows** (PowerShell, no admin needed)

```powershell
irm https://raw.githubusercontent.com/jacksonsieben/vuoro/main/install.ps1 | iex
```

The script picks the right package: `.deb` on Debian/Ubuntu, `.rpm` on
Fedora/openSUSE, the AppImage everywhere else, `.dmg` on macOS, and the
installer on Windows. Then it starts vuoro. **Arch**: `yay -S vuoro-bin`. You
can also download a file from
[Releases](https://github.com/jacksonsieben/vuoro/releases).

macOS builds are not notarized yet. The script clears the quarantine flag; if
you install the `.dmg` by hand, right-click the app and choose *Open* the first
time.

### From source

```sh
cd app && bun install && bun run tauri build --no-bundle
./target/release/vuoro          # the app, in the tray
```

On Linux the app offers to fix i2c access itself. By hand, the fix is:

```sh
sudo modprobe i2c-dev && echo i2c-dev | sudo tee /etc/modules-load.d/vuoro-i2c.conf
echo 'KERNEL=="i2c-[0-9]*", SUBSYSTEM=="i2c-dev", TAG+="uaccess"' | sudo tee /etc/udev/rules.d/60-vuoro-i2c.rules
sudo udevadm control --reload && sudo udevadm trigger --subsystem-match=i2c-dev --action=change
```

### Headless

For a machine without a desktop, `cargo install --path crates/vuoro-cli`
gives `vuoro-cli`, the same commands without the GUI. Run `vuoro-cli run` as
a user service with `contrib/vuoro.service`. Only one engine runs per user:
a second one, from the app or the CLI, refuses to start.

## CLI

The app binary takes the same commands, so `vuoro monitors` works too.

```text
vuoro monitors [--caps]      monitors, DDC/CI support, current input
vuoro usb                    connected USB devices, to pick triggers
vuoro switch <monitor> <in>  switch now, e.g. `vuoro switch asus hdmi1`
vuoro status                 are the triggers here or away?
vuoro run                    the engine without the tray
vuoro config-path            where the config lives
```

## Config

Usually edited from the settings window. The file is plain TOML, at
`~/.config/vuoro/config.toml` on Linux, `~/Library/Application Support/vuoro/`
on macOS, or `%APPDATA%\vuoro\config\` on Windows. The daemon reloads it when
it changes.

```toml
trigger_mode = "any"   # or "all"
debounce_ms = 400
verify = true

[[triggers]]
kind = "usb"
name = "Logi Bolt receiver"
vendor_id = 0x046d
product_id = 0xc548

[[monitors]]
id = "AUS:XG27AQDMGR:TCLMTF153003"   # from `vuoro monitors`
name = "ASUS XG27AQDMG"
enabled = true
here = 0x0f   # DisplayPort 1
away = 0x11   # HDMI 1
```

## Tips

- **Turn off the monitor's automatic input search** in its menu. Otherwise,
  when the other computer sleeps, the monitor finds no signal and jumps back.
- Monitors often advertise a wrong input list. Use **Try** in the settings
  window: it shows an input for 5 seconds and comes back.

## Prior art

[display-switch](https://github.com/haimgel/display-switch) pioneered
USB-triggered DDC switching. It expects to run on every computer, and each one
pulls the monitors toward itself. vuoro is built for the case where you can
only install on one side, and adds a settings UI.

## Layout

```text
crates/vuoro-core   config, DDC/CI monitors, USB, the switching engine
crates/vuoro-cli    the commands, and `vuoro-cli`, a headless binary
app/                the `vuoro` app: tray, engine, settings window (Tauri 2 + Svelte)
```

`cd app && bun run dev` previews the UI in a browser with sample data.

## License

MIT or Apache-2.0, at your option.

[ddc-hi]: https://crates.io/crates/ddc-hi
[nusb]: https://crates.io/crates/nusb
