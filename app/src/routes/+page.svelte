<script lang="ts">
  import { onMount } from "svelte";
  import {
    api,
    hex,
    onStatus,
    onUpdate,
    usbLabel,
    type Config,
    type EngineStatus,
    type SystemCheck,
    type UpdateStatus,
    type InputOption,
    type MonitorInfo,
    type MonitorRule,
    type Presence,
    type UsbDevice,
    type UsbTrigger,
  } from "$lib/api";

  let config = $state<Config | null>(null);
  let monitors = $state<MonitorInfo[]>([]);
  let devices = $state<UsbDevice[]>([]);
  let inputs = $state<InputOption[]>([]);
  let path = $state("");
  let presence = $state<Presence>("none");
  let scanning = $state(false);
  let saved = $state<"idle" | "saving" | "saved" | "error">("idle");
  let toast = $state("");
  let trying = $state<string | null>(null);
  let engine = $state<EngineStatus | null>(null);
  let check = $state<SystemCheck | null>(null);
  let autostart = $state<boolean | null>(null);
  let fixing = $state(false);
  let update = $state<UpdateStatus | null>(null);

  // ---- loading -------------------------------------------------------------

  // Until the first answer, configured monitors are unknown, not absent.
  let scanned = $state(false);

  async function scan(rescan = false) {
    scanning = true;
    try {
      // Current inputs first (instant from the engine), then the advertised
      // inputs, which a monitor can take a second to report.
      [monitors, devices] = await Promise.all([api.monitors({ rescan }), api.usb()]);
      scanned = true;
      scanning = false;
      monitors = await api.monitors({ caps: true });
    } catch (e) {
      flash(String(e));
    } finally {
      scanning = false;
      scanned = true;
    }
  }

  async function refreshUsb() {
    try {
      devices = await api.usb();
      if (config) presence = await api.presence($state.snapshot(config));
    } catch {}
  }

  onMount(() => {
    let unlisten = () => {};
    let unlistenUpdate = () => {};
    onStatus((s) => (engine = s)).then((u) => (unlisten = u));
    onUpdate((s) => (update = s)).then((u) => (unlistenUpdate = u));
    api.updateStatus().then((s) => (update = s));
    (async () => {
      [engine, check, autostart] = await Promise.all([
        api.status(),
        api.systemCheck(),
        api.getAutostart().catch(() => null),
      ]);
      const [loaded, known, p] = await Promise.all([api.load(), api.knownInputs(), api.configPath()]);
      // Mark it saved before it becomes state, or autosave writes it back.
      lastSaved = JSON.stringify(loaded);
      [config, inputs, path] = [loaded, known, p];
      await scan();
      await refreshUsb();
    })();
    const t = setInterval(refreshUsb, 2000);
    return () => {
      clearInterval(t);
      unlisten();
      unlistenUpdate();
    };
  });

  // ---- autosave --------------------------------------------------------------

  let lastSaved = "";
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    if (!config) return;
    const snap = JSON.stringify(config);
    if (snap === lastSaved) return;
    clearTimeout(saveTimer);
    saved = "saving";
    saveTimer = setTimeout(async () => {
      try {
        await api.save(JSON.parse(snap));
        lastSaved = snap;
        saved = "saved";
        presence = await api.presence(JSON.parse(snap));
      } catch (e) {
        saved = "error";
        flash(String(e));
      }
    }, 400);
  });

  let toastTimer: ReturnType<typeof setTimeout> | undefined;
  function flash(msg: string) {
    toast = msg;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = ""), 4000);
  }

  // ---- triggers --------------------------------------------------------------

  const sameDevice = (t: UsbTrigger, d: { vendor_id: number; product_id: number }) =>
    t.vendor_id === d.vendor_id && t.product_id === d.product_id;

  function isTrigger(d: UsbDevice) {
    return config?.triggers.some((t) => sameDevice(t, d)) ?? false;
  }

  function toggleTrigger(d: UsbDevice) {
    if (!config) return;
    if (isTrigger(d)) {
      config.triggers = config.triggers.filter((t) => !sameDevice(t, d));
    } else {
      config.triggers.push({
        kind: "usb",
        name: usbLabel(d),
        vendor_id: d.vendor_id,
        product_id: d.product_id,
      });
    }
  }

  // Triggers configured but not plugged in right now (e.g. on the other PC).
  let absentTriggers = $derived(
    config?.triggers.filter((t) => !devices.some((d) => sameDevice(t, d))) ?? [],
  );

  // ---- monitors --------------------------------------------------------------

  type Row = { key: string; info?: MonitorInfo; rule?: MonitorRule };
  let rows = $derived.by<Row[]>(() => {
    const out: Row[] = monitors.map((m) => ({
      key: m.key,
      info: m,
      rule: config?.monitors.find((r) => r.id === m.key),
    }));
    if (!scanned) return out;
    for (const r of config?.monitors ?? []) {
      if (!out.some((o) => o.key === r.id)) out.push({ key: r.id, rule: r });
    }
    return out;
  });

  function ruleFor(row: Row): MonitorRule {
    let r = config!.monitors.find((m) => m.id === row.key);
    if (!r) {
      config!.monitors.push({ id: row.key, name: row.info?.name ?? row.key, enabled: true });
      r = config!.monitors[config!.monitors.length - 1];
    }
    return r;
  }

  function setInput(row: Row, which: "here" | "away", value: string) {
    const r = ruleFor(row);
    if (value === "") delete r[which];
    else r[which] = Number(value);
  }

  function forget(row: Row) {
    if (!config) return;
    config.monitors = config.monitors.filter((m) => m.id !== row.key);
  }

  function inputName(v: number | null | undefined) {
    if (v == null) return "—";
    return inputs.find((i) => i.value === v)?.name ?? `0x${hex(v, 2)}`;
  }

  async function tryIt(row: Row, value: number | undefined) {
    if (value == null) return;
    trying = row.key;
    flash(`Showing ${inputName(value)} for 5 seconds…`);
    try {
      flash(await api.tryInput(row.key, value, 5));
    } catch (e) {
      flash(String(e));
    } finally {
      trying = null;
      scan();
    }
  }

  // ---- app -------------------------------------------------------------------

  async function fixAccess() {
    fixing = true;
    try {
      check = await api.fixDdcAccess();
      if (check.ddc_access === "ok") {
        flash("Monitors are reachable now");
        scan();
      }
    } catch (e) {
      flash(String(e));
    } finally {
      fixing = false;
    }
  }

  async function toggleAutostart(on: boolean) {
    try {
      autostart = await api.setAutostart(on);
    } catch (e) {
      flash(String(e));
    }
  }

  function ago(secs: string | null): string {
    if (!secs) return "";
    const m = Math.round((Date.now() / 1000 - Number(secs)) / 60);
    if (m < 1) return "just now";
    if (m < 60) return `${m} min ago`;
    const h = Math.round(m / 60);
    return h < 24 ? `${h} h ago` : `${Math.round(h / 24)} d ago`;
  }

  let updateLine = $derived.by(() => {
    const u = update;
    if (!u) return "";
    if (!u.supported) return u.unsupported_reason ?? "Updates aren't available for this build.";
    if (u.installing) return `Installing ${u.available}… vuoro restarts by itself.`;
    if (u.checking) return "Checking…";
    if (u.error) return `Couldn't check: ${u.error}`;
    if (u.available) return `Version ${u.available} is ready to install.`;
    return u.last_checked ? `Up to date · checked ${ago(u.last_checked)}` : "Checks a few seconds after start, then every 6 hours.";
  });

  async function sendNow(side: "here" | "away") {
    await api.applyNow(side);
    flash(side === "here" ? "Switching monitors to this computer…" : "Sending monitors to the other computer…");
  }

  // The pill: the engine's word when it runs, else what the config implies.
  let pill = $derived.by<{ cls: string; text: string }>(() => {
    if (engine?.error) return { cls: "error", text: "Not running" };
    if (engine && !engine.running) return { cls: "none", text: "Starting…" };
    if (engine?.paused) return { cls: "paused", text: "Paused" };
    const p: Presence = engine?.presence ?? presence;
    return {
      here: { cls: "here", text: "Desk is here" },
      away: { cls: "away", text: "Desk is away" },
      none: { cls: "none", text: "No triggers yet" },
    }[p];
  });
</script>

<main>
  <header>
    <div class="brand">
      <span class="logo" aria-hidden="true">
        <svg viewBox="0 0 24 24"><rect x="2.5" y="4" width="19" height="13" rx="2.5" /><path d="M9 20.5h6M12 17v3.5M8 10.5h5.5m0 0-2-2m2 2-2 2" /></svg>
      </span>
      <div>
        <h1>vuoro</h1>
        <p class="sub">Your monitors follow your keyboard.</p>
      </div>
    </div>
    <span class="pill {pill.cls}" title={engine?.last ?? ""}><i></i>{pill.text}</span>
  </header>

  {#if config && config.triggers.length === 0}
    <div class="banner welcome">
      <div class="grow">
        <strong>Welcome. Two steps and you're set.</strong>
        <ol>
          <li>Under <em>Triggers</em>, switch on a USB device your KVM moves, like the mouse or keyboard receiver.</li>
          <li>Under <em>Monitors</em>, pick the input for <em>while here</em> (this computer) and <em>when away</em> (the other one). <em>Try</em> shows an input for 5 seconds.</li>
        </ol>
        <span>Then press your KVM's button. vuoro keeps running in the tray.</span>
      </div>
    </div>
  {/if}

  {#if check && check.ddc_access !== "ok"}
    <div class="banner warn">
      <div class="grow">
        <strong>Monitors can't be reached yet</strong>
        <span>{check.detail}</span>
      </div>
      {#if check.can_fix}
        <button class="solid" onclick={fixAccess} disabled={fixing}>{fixing ? "Fixing…" : "Fix"}</button>
      {/if}
    </div>
  {/if}

  {#if engine?.error}
    <div class="banner warn">
      <div class="grow">
        <strong>Automatic switching is off</strong>
        <span>{engine.error}</span>
      </div>
    </div>
  {/if}

  {#if config}
    <section>
      <div class="section-head">
        <div>
          <h2>Triggers</h2>
          <p class="hint">USB devices your KVM moves. While they are connected, this computer has the desk.</p>
        </div>
        <div class="seg" role="radiogroup" aria-label="Trigger mode">
          <button class={{ on: config.trigger_mode === "any" }} onclick={() => (config!.trigger_mode = "any")} title="Any selected device present">Any</button>
          <button class={{ on: config.trigger_mode === "all" }} onclick={() => (config!.trigger_mode = "all")} title="All selected devices present">All</button>
        </div>
      </div>

      <ul class="list">
        {#each devices as d (`${d.vendor_id}:${d.product_id}`)}
          <li>
            <label class="row">
              <span class="grow">
                <span class="name">{usbLabel(d)}</span>
                <span class="mono">{hex(d.vendor_id)}:{hex(d.product_id)}</span>
              </span>
              <input type="checkbox" class="switch" checked={isTrigger(d)} onchange={() => toggleTrigger(d)} />
            </label>
          </li>
        {/each}
        {#each absentTriggers as t (`${t.vendor_id}:${t.product_id}`)}
          <li class="absent">
            <div class="row">
              <span class="grow">
                <span class="name">{t.name || "USB device"}</span>
                <span class="mono">{hex(t.vendor_id)}:{hex(t.product_id)} · not connected</span>
              </span>
              <button class="ghost" onclick={() => (config!.triggers = config!.triggers.filter((x) => x !== t))}>Remove</button>
            </div>
          </li>
        {/each}
      </ul>
    </section>

    <section>
      <div class="section-head">
        <div>
          <h2>Monitors</h2>
          <p class="hint">Pick the input each monitor shows while the desk is here, and once it moves away.</p>
        </div>
        <button class="ghost" onclick={() => scan(true)} disabled={scanning}>{scanning ? "Scanning…" : "Rescan"}</button>
      </div>

      {#if !scanned}
        <div class="card skeleton">Looking for monitors over DDC/CI…</div>
      {/if}

      {#each rows as row (row.key)}
        {const r = $derived(row.rule)}
        {const ok = $derived(row.info?.ddc ?? false)}
        <article class={["card", { muted: !row.info || !ok || r?.enabled === false }]}>
          <div class="card-head">
            <div class="grow">
              <div class="name big">{row.info?.name || r?.name || row.key}</div>
              <div class="meta">
                {#if !row.info}
                  <span class="badge off">Not connected</span>
                {:else if ok}
                  <span class="badge ok">DDC/CI</span>
                  <span>on {inputName(row.info.current_input)}</span>
                {:else}
                  <span class="badge no">No DDC/CI</span>
                  <span>can't be switched</span>
                {/if}
                {#if row.info}<span class="mono">{row.info.location}</span>{/if}
              </div>
            </div>
            {#if ok}
              <input
                type="checkbox"
                class="switch"
                checked={r?.enabled ?? false}
                onchange={(e) => (ruleFor(row).enabled = e.currentTarget.checked)}
                aria-label="Switch this monitor"
              />
            {:else if !row.info}
              <button class="ghost" onclick={() => forget(row)}>Forget</button>
            {/if}
          </div>

          {#if ok}
            <div class="flows">
              {#each [["here", "While here"], ["away", "When away"]] as [which, label] (which)}
                {const value = $derived(r?.[which as "here" | "away"])}
                <div class="flow">
                  <span class="flow-label">{label}</span>
                  <div class="flow-ctl">
                    <select value={value ?? ""} onchange={(e) => setInput(row, which as "here" | "away", e.currentTarget.value)}>
                      <option value="">Leave as is</option>
                      {#each inputs as i (i.value)}
                        <option value={i.value}>
                          {i.name}{row.info?.advertised_inputs.includes(i.value) ? "  •" : ""}
                        </option>
                      {/each}
                    </select>
                    <button class="ghost small" disabled={value == null || trying !== null} onclick={() => tryIt(row, value)} title="Show this input for 5 seconds, then come back">
                      {trying === row.key ? "…" : "Try"}
                    </button>
                  </div>
                </div>
              {/each}
            </div>
            {#if row.info && row.info.advertised_inputs.length}
              <p class="hint tiny">• advertised by the monitor; the list is often incomplete, use Try to check.</p>
            {/if}
          {/if}
        </article>
      {/each}
    </section>

    <section>
      <div class="section-head">
        <div>
          <h2>App</h2>
          <p class="hint">vuoro lives in the tray. Closing this window keeps it running.</p>
        </div>
      </div>
      <ul class="list">
        {#if check}
          <li>
            <div class="row">
              <span class="grow">
                <span class="name">Monitor access <span class={["dot", check.ddc_access === "ok" ? "ok" : "bad"]}></span></span>
                <span class="hint">{check.ddc_access === "ok" ? `Ready. ${check.detail}` : check.detail}</span>
              </span>
              {#if check.ddc_access !== "ok" && check.can_fix}
                <button class="solid" onclick={fixAccess} disabled={fixing}>{fixing ? "Fixing…" : "Fix"}</button>
              {/if}
            </div>
          </li>
        {/if}
        {#if update}
          <li>
            <div class="row">
              <span class="grow">
                <span class="name">vuoro {update.current}</span>
                <span class="hint">{updateLine}</span>
              </span>
              {#if update.supported}
                {#if update.available}
                  <button class="solid" disabled={update.installing} onclick={() => api.installUpdate()}>Install and restart</button>
                {:else}
                  <button class="ghost" disabled={update.checking || update.installing} onclick={async () => (update = await api.checkUpdate())}>Check now</button>
                {/if}
              {/if}
            </div>
          </li>
          {#if update.supported}
            <li>
              <label class="row">
                <span class="grow">
                  <span class="name">Install updates automatically</span>
                  <span class="hint">Downloads, checks the signature, installs and restarts in a second.</span>
                </span>
                <input type="checkbox" class="switch" bind:checked={config.auto_update} />
              </label>
            </li>
          {/if}
        {/if}
        {#if autostart !== null}
          <li>
            <label class="row">
              <span class="grow">
                <span class="name">Open at login</span>
                <span class="hint">Starts quietly in the tray.</span>
              </span>
              <input type="checkbox" class="switch" checked={autostart} onchange={(e) => toggleAutostart(e.currentTarget.checked)} />
            </label>
          </li>
        {/if}
        <li>
          <label class="row">
            <span class="grow">
              <span class="name">Pause automatic switching</span>
              <span class="hint">Keep watching the triggers, but leave the monitors alone.</span>
            </span>
            <input type="checkbox" class="switch" checked={engine?.paused ?? false} disabled={!engine?.running} onchange={(e) => api.setPaused(e.currentTarget.checked)} />
          </label>
        </li>
        <li>
          <div class="row">
            <span class="grow">
              <span class="name">Switch now</span>
              <span class="hint">{engine?.last ? `Last: ${engine.last}` : "Move every monitor by hand."}</span>
            </span>
            <button class="ghost" disabled={!engine?.running} onclick={() => sendNow("here")}>This computer</button>
            <button class="ghost" disabled={!engine?.running} onclick={() => sendNow("away")}>Other computer</button>
          </div>
        </li>
      </ul>
    </section>

    <footer>
      <span class="mono" title="Config file">{path}</span>
      <span class="save {saved}">
        {#if saved === "saving"}Saving…{:else if saved === "saved"}Saved · the daemon reloads it{:else if saved === "error"}Not saved{/if}
      </span>
    </footer>
  {/if}

  {#if toast}<div class="toast" role="status">{toast}</div>{/if}
</main>

<style>
  :global(:root) {
    --bg: #f6f5f2;
    --panel: #ffffff;
    --line: #e7e4dd;
    --text: #1d1c1a;
    --soft: #6f6b63;
    --accent: #2f6f5e;
    --accent-soft: #e2efe9;
    --warn: #9a5b13;
    --warn-soft: #f6ead9;
    --off: #8b877f;
    --radius: 14px;
    color-scheme: light dark;
    font-family: Inter, ui-sans-serif, system-ui, -apple-system, "Segoe UI", sans-serif;
    font-size: 14px;
    line-height: 1.45;
    color: var(--text);
    background: var(--bg);
    -webkit-font-smoothing: antialiased;
  }
  @media (prefers-color-scheme: dark) {
    :global(:root) {
      --bg: #151514;
      --panel: #1e1e1c;
      --line: #2e2d2a;
      --text: #ecebe7;
      --soft: #9b978e;
      --accent: #7cc4ab;
      --accent-soft: #1f3530;
      --warn: #e0a55a;
      --warn-soft: #3a2c1b;
      --off: #77736b;
    }
  }
  :global(body) {
    margin: 0;
  }

  main {
    max-width: 720px;
    margin: 0 auto;
    padding: 28px 28px 72px;
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    margin-bottom: 28px;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .logo {
    width: 40px;
    height: 40px;
    border-radius: 12px;
    background: var(--accent);
    display: grid;
    place-items: center;
  }
  .logo svg {
    width: 24px;
    height: 24px;
    fill: none;
    stroke: var(--panel);
    stroke-width: 1.7;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  h1 {
    font-size: 20px;
    margin: 0;
    letter-spacing: -0.01em;
  }
  h2 {
    font-size: 15px;
    margin: 0 0 2px;
  }
  .sub,
  .hint {
    margin: 0;
    color: var(--soft);
  }
  .hint.tiny {
    font-size: 12px;
    margin-top: 10px;
  }

  .pill {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px;
    border-radius: 999px;
    border: 1px solid var(--line);
    background: var(--panel);
    font-weight: 500;
    white-space: nowrap;
  }
  .pill i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--off);
  }
  .pill.here i {
    background: var(--accent);
    box-shadow: 0 0 0 4px var(--accent-soft);
  }
  .pill.paused i,
  .pill.error i {
    background: var(--warn);
  }
  .pill.away i {
    background: var(--warn);
    box-shadow: 0 0 0 4px var(--warn-soft);
  }

  section {
    margin-bottom: 28px;
  }
  .section-head {
    display: flex;
    justify-content: space-between;
    align-items: flex-end;
    gap: 16px;
    margin-bottom: 12px;
  }

  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    overflow: hidden;
  }
  .list li + li {
    border-top: 1px solid var(--line);
  }
  .row {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 11px 16px;
    cursor: pointer;
  }
  .absent .row {
    cursor: default;
  }
  .absent .name {
    color: var(--soft);
  }
  .grow {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .name {
    font-weight: 500;
  }
  .name.big {
    font-size: 15px;
  }
  .mono {
    font-family: ui-monospace, "JetBrains Mono", Menlo, Consolas, monospace;
    font-size: 12px;
    color: var(--soft);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .card {
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    padding: 16px;
    margin-bottom: 12px;
    transition: opacity 0.2s;
  }
  .card.muted .card-head {
    opacity: 0.75;
  }
  .card.skeleton {
    color: var(--soft);
  }
  .card-head {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    color: var(--soft);
    margin-top: 4px;
  }
  .badge {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.02em;
    padding: 2px 8px;
    border-radius: 999px;
  }
  .badge.ok {
    color: var(--accent);
    background: var(--accent-soft);
  }
  .badge.no {
    color: var(--warn);
    background: var(--warn-soft);
  }
  .badge.off {
    color: var(--off);
    border: 1px solid var(--line);
  }

  .flows {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
    margin-top: 16px;
  }
  @media (max-width: 600px) {
    .flows {
      grid-template-columns: 1fr;
    }
  }
  .flow {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .flow-label {
    font-size: 12px;
    font-weight: 600;
    color: var(--soft);
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }
  .flow-ctl {
    display: flex;
    gap: 8px;
  }

  select {
    flex: 1;
    font: inherit;
    color: inherit;
    background: var(--bg);
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 8px 10px;
  }
  select:focus-visible,
  button:focus-visible,
  .switch:focus-visible {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }

  button {
    font: inherit;
    cursor: pointer;
  }
  .ghost {
    color: var(--text);
    background: transparent;
    border: 1px solid var(--line);
    border-radius: 10px;
    padding: 6px 12px;
    font-weight: 500;
  }
  .ghost:hover:not(:disabled) {
    background: var(--bg);
  }
  .ghost:disabled {
    opacity: 0.45;
    cursor: default;
  }
  .ghost.small {
    padding: 6px 10px;
  }

  .seg {
    display: inline-flex;
    padding: 3px;
    border-radius: 10px;
    background: var(--panel);
    border: 1px solid var(--line);
  }
  .seg button {
    border: 0;
    background: transparent;
    color: var(--soft);
    border-radius: 7px;
    padding: 4px 12px;
    font-weight: 500;
  }
  .seg button.on {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .switch {
    appearance: none;
    flex: none;
    width: 36px;
    height: 22px;
    margin: 0;
    border-radius: 999px;
    background: var(--line);
    position: relative;
    cursor: pointer;
    transition: background 0.15s;
  }
  .switch::after {
    content: "";
    position: absolute;
    top: 3px;
    left: 3px;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--panel);
    box-shadow: 0 1px 2px rgb(0 0 0 / 0.25);
    transition: transform 0.15s;
  }
  .switch:checked {
    background: var(--accent);
  }
  .switch:checked::after {
    transform: translateX(14px);
  }

  .banner {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 14px 16px;
    border-radius: var(--radius);
    margin-bottom: 20px;
  }
  .banner.warn {
    background: var(--warn-soft);
    color: var(--text);
    border: 1px solid color-mix(in srgb, var(--warn) 30%, transparent);
  }
  .banner strong {
    display: block;
  }
  .banner span {
    color: var(--soft);
  }
  .banner.welcome {
    background: var(--accent-soft);
    border: 1px solid color-mix(in srgb, var(--accent) 25%, transparent);
  }
  .banner ol {
    margin: 8px 0;
    padding-left: 20px;
    color: var(--text);
  }
  .banner li + li {
    margin-top: 4px;
  }
  .dot {
    display: inline-block;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    margin-left: 6px;
    vertical-align: middle;
  }
  .dot.ok {
    background: var(--accent);
  }
  .dot.bad {
    background: var(--warn);
  }
  .solid {
    border: 0;
    border-radius: 10px;
    padding: 8px 16px;
    font-weight: 600;
    background: var(--accent);
    color: var(--panel);
  }
  .solid:disabled {
    opacity: 0.6;
  }
  .row .hint {
    font-size: 12px;
  }

  footer {
    display: flex;
    justify-content: space-between;
    gap: 16px;
    color: var(--soft);
    font-size: 12px;
  }
  .save.saved {
    color: var(--accent);
  }
  .save.error {
    color: var(--warn);
  }

  .toast {
    position: fixed;
    left: 50%;
    bottom: 20px;
    transform: translateX(-50%);
    background: var(--text);
    color: var(--bg);
    padding: 10px 16px;
    border-radius: 12px;
    max-width: 80vw;
    box-shadow: 0 8px 24px rgb(0 0 0 / 0.18);
  }
</style>
