import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { mockInvoke } from "./mock";

// Outside Tauri (plain `vite dev` in a browser) answer with sample data, so
// the UI can be worked on and previewed without hardware.
const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
const invoke = <T>(cmd: string, args?: Record<string, unknown>): Promise<T> =>
  inTauri ? tauriInvoke<T>(cmd, args) : (mockInvoke(cmd, args) as Promise<T>);

export type TriggerMode = "any" | "all";

export interface UsbTrigger {
  kind: "usb";
  name: string;
  vendor_id: number;
  product_id: number;
  serial?: string;
}

export interface MonitorRule {
  id: string;
  name: string;
  enabled: boolean;
  here?: number;
  away?: number;
}

export interface Config {
  trigger_mode: TriggerMode;
  debounce_ms: number;
  verify: boolean;
  triggers: UsbTrigger[];
  monitors: MonitorRule[];
}

export interface MonitorInfo {
  key: string;
  name: string;
  location: string;
  ddc: boolean;
  current_input: number | null;
  advertised_inputs: number[];
}

export interface UsbDevice {
  vendor_id: number;
  product_id: number;
  manufacturer: string | null;
  product: string | null;
  serial: string | null;
}

export interface InputOption {
  value: number;
  name: string;
}

export type Presence = "here" | "away" | "none";

export const api = {
  knownInputs: () => invoke<InputOption[]>("known_inputs"),
  monitors: () => invoke<MonitorInfo[]>("list_monitors"),
  usb: () => invoke<UsbDevice[]>("list_usb"),
  configPath: () => invoke<string>("config_path"),
  load: () => invoke<Config>("load_config"),
  save: (config: Config) => invoke<void>("save_config", { config }),
  presence: (config: Config) => invoke<Presence>("presence", { config }),
  tryInput: (key: string, input: number, seconds: number) =>
    invoke<string>("try_input", { key, input, seconds }),
};

export const hex = (n: number, w = 4) => n.toString(16).padStart(w, "0");

export function usbLabel(d: UsbDevice): string {
  const { manufacturer: m, product: p } = d;
  if (m && p && !p.startsWith(m)) return `${m} ${p}`;
  return p ?? `${hex(d.vendor_id)}:${hex(d.product_id)}`;
}
