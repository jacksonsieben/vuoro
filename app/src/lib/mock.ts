// Sample answers for previewing the UI in a browser. Not used inside Tauri.
let config = {
  trigger_mode: "any",
  debounce_ms: 400,
  verify: true,
  auto_update: true,
  triggers: [{ kind: "usb", name: "Logitech USB Receiver", vendor_id: 0x046d, product_id: 0xc548 }],
  monitors: [{ id: "AUS:XG27AQDMGR:TCLMTF153003", name: "ASUS XG27AQDMG", enabled: true, here: 0x0f, away: 0x11 }],
};

const monitors = [
  { key: "AUS:XG27AQDMGR:TCLMTF153003", name: "ASUS XG27AQDMGR", location: "/dev/i2c-9", ddc: true, current_input: 0x0f, advertised_inputs: [0x0f, 0x11, 0x12] },
  { key: "BNQ:BenQ GW2480:ET4AK02932SL0", name: "BenQ GW2480", location: "/dev/i2c-6", ddc: true, current_input: 0x11, advertised_inputs: [0x01, 0x0f, 0x11] },
  { key: "BOE:0x0a9f:", name: "Built-in display", location: "/dev/i2c-3", ddc: false, current_input: null, advertised_inputs: [] },
];

const usb = [
  { vendor_id: 0x046d, product_id: 0xc539, manufacturer: "Logitech", product: "USB Receiver", serial: null },
  { vendor_id: 0x046d, product_id: 0xc548, manufacturer: "Logitech", product: "USB Receiver", serial: null },
  { vendor_id: 0x1038, product_id: 0x2206, manufacturer: "SteelSeries ApS", product: "Arctis Nova 7X", serial: null },
];

const inputs = [
  [0x0f, "DisplayPort 1"], [0x10, "DisplayPort 2"], [0x11, "HDMI 1"], [0x12, "HDMI 2"],
  [0x13, "HDMI 3"], [0x1b, "USB-C"], [0x03, "DVI 1"], [0x04, "DVI 2"], [0x01, "VGA 1"], [0x02, "VGA 2"],
].map(([value, name]) => ({ value, name }));

let autostart = true;

const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

export async function mockInvoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> {
  switch (cmd) {
    case "known_inputs": return inputs;
    case "list_monitors": await wait(600); return monitors;
    case "list_usb": return usb;
    case "config_path": return "~/.config/vuoro/config.toml";
    case "load_config": return structuredClone(config);
    case "save_config": config = structuredClone(args!.config as typeof config); return;
    case "presence": return "here";
    case "engine_status": return { running: true, error: null, presence: "here", paused: false, last: "ASUS XG27AQDMGR → DisplayPort 1" };
    case "set_paused": case "apply_now": return;
    case "get_autostart": return autostart;
    case "set_autostart": autostart = args!.enabled as boolean; return autostart;
    case "system_check": return { os: "linux", ddc_access: "ok", detail: "9 i2c buses reachable.", can_fix: false };
    case "fix_ddc_access": return { os: "linux", ddc_access: "ok", detail: "9 i2c buses reachable.", can_fix: false };
    case "update_status": case "check_update":
      return { current: "0.1.1", supported: true, unsupported_reason: null, available: null, checking: false, installing: false, error: null, last_checked: String(Math.floor(Date.now() / 1000) - 600) };
    case "install_update": return;
    case "try_input": await wait(1500); return "Back on DisplayPort 1";
    default: throw new Error(`mock: unknown command ${cmd}`);
  }
}
