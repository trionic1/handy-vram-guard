(() => {
  if (window.__handyVramGuardLoaded) {
    if (typeof window.__handyVramPluginInitData === "function") {
      window.__handyVramPluginInitData();
    }
    return;
  }
  window.__handyVramGuardLoaded = true;

  const state = {
    active: false,
    models: [],
    gpus: [],
    config: null,
    telemetry: null,
    logs: [],
    initDone: false,
    switching: false
  };

  function emit(payload) {
    try {
      if (typeof window.__handyVramPluginEmit === "function") {
        window.__handyVramPluginEmit(JSON.stringify(payload));
      }
    } catch (_) {}
  }

  async function tauriInvoke(cmd, args) {
    if (!window.__TAURI_INTERNALS__ || typeof window.__TAURI_INTERNALS__.invoke !== "function") {
      throw new Error("Tauri invoke unavailable");
    }
    return await window.__TAURI_INTERNALS__.invoke(cmd, args || {});
  }

  window.__handyVramPluginInitData = async function () {
    for (let attempt = 0; attempt < 25; attempt++) {
      try {
        if (!window.__TAURI_INTERNALS__ || typeof window.__TAURI_INTERNALS__.invoke !== "function") {
          await new Promise((r) => setTimeout(r, 250));
          continue;
        }
        const [models, settings] = await Promise.all([
          tauriInvoke("get_available_models"),
          tauriInvoke("get_app_settings")
        ]);
        const downloaded = (Array.isArray(models) ? models : []).filter((m) => m && m.is_downloaded);
        state.models = downloaded;
        state.initDone = true;
        emit({
          type: "initData",
          models: downloaded.map((m) => ({
            id: m.id,
            name: m.name,
            size_mb: m.size_mb || 0
          })),
          selected_model: (settings && settings.selected_model) || "",
          transcribe_accelerator: (settings && settings.transcribe_accelerator) || "auto"
        });
        renderModelOptions();
        return;
      } catch (_) {
        await new Promise((r) => setTimeout(r, 300));
      }
    }
  };

  window.__handyVramPluginSwitch = async function (targetMode, modelId, accelerator) {
    if (state.switching) {
      emit({ type: "switchResult", ok: false, targetMode, modelId, error: "Switch already in progress" });
      return;
    }
    state.switching = true;
    updateTelemetryUi();
    try {
      if (accelerator) {
        await tauriInvoke("change_transcribe_accelerator_setting", { accelerator });
      }
      await tauriInvoke("set_active_model", { modelId });
      const settings = await tauriInvoke("get_app_settings");
      emit({
        type: "switchResult",
        ok: true,
        targetMode,
        modelId,
        activeModel: (settings && settings.selected_model) || modelId,
        accelerator: (settings && settings.transcribe_accelerator) || "auto"
      });
    } catch (err) {
      emit({
        type: "switchResult",
        ok: false,
        targetMode,
        modelId,
        error: String(err && err.message ? err.message : err)
      });
    } finally {
      state.switching = false;
      updateTelemetryUi();
    }
  };

  window.__handyVramPluginPushState = function (payload) {
    if (!payload) return;
    const prevDebug = state.config ? !!state.config.debug_logging : false;
    if (payload.config) state.config = payload.config;
    const nextDebug = state.config ? !!state.config.debug_logging : false;

    if (Array.isArray(payload.gpus)) {
      const changed = JSON.stringify(state.gpus) !== JSON.stringify(payload.gpus) || prevDebug !== nextDebug;
      state.gpus = payload.gpus;
      if (changed) renderGpuOptions();
    } else if (prevDebug !== nextDebug) {
      renderGpuOptions();
    }

    if (payload.telemetry) state.telemetry = payload.telemetry;
    if (Array.isArray(payload.logs)) state.logs = payload.logs;

    updateNavDot();
    if (payload.config && !isPanelEditing()) {
      syncConfigToPanel();
    }
    updateTelemetryUi();
  };

  function isPanelEditing() {
    const panel = document.getElementById("handy-vram-guard-panel");
    const active = document.activeElement;
    return !!(panel && active && panel.contains(active) && ["INPUT", "SELECT"].includes(active.tagName));
  }

  function findLayoutNodes() {
    const sidebars = document.querySelectorAll("div.border-e.border-line");
    let navList = null;
    for (const sb of sidebars) {
      const candidate = sb.querySelector("div.border-t.border-line");
      if (candidate) {
        navList = candidate;
        break;
      }
    }
    const scrollContainer = document.querySelector("div.flex-1.overflow-y-auto");
    let reactContent = null;
    if (scrollContainer) {
      for (const child of scrollContainer.children) {
        if (child.id !== "handy-vram-guard-panel") {
          reactContent = child;
          break;
        }
      }
    }
    return { navList, scrollContainer, reactContent };
  }

  function ensureStyles() {
    if (document.getElementById("handy-vram-guard-styles")) return;
    const style = document.createElement("style");
    style.id = "handy-vram-guard-styles";
    style.textContent = `
      #handy-vram-guard-panel,
      #handy-vram-guard-panel * {
        box-sizing: border-box;
      }
      #handy-vram-guard-panel {
        width: 100%;
        max-width: 680px;
        margin: 0 auto;
        padding: 16px 16px 22px;
        display: none;
        flex-direction: column;
        gap: 12px;
        color: var(--color-text, #f3f4f6);
        user-select: none;
        overflow-x: hidden;
      }
      #handy-vram-guard-panel.vg-visible {
        display: flex;
      }
      .vg-header {
        display: flex;
        flex-direction: column;
        gap: 3px;
        padding: 0 2px;
      }
      .vg-header-title {
        font-size: 16px;
        font-weight: 700;
        letter-spacing: -0.01em;
      }
      .vg-header-sub {
        font-size: 12.5px;
        opacity: 0.72;
        line-height: 1.4;
      }
      .vg-card {
        border: 1px solid color-mix(in srgb, var(--color-text, #fff) 13%, transparent);
        background: color-mix(in srgb, var(--color-text, #fff) 4%, transparent);
        border-radius: 12px;
        padding: 13px 15px;
        display: flex;
        flex-direction: column;
        gap: 10px;
        min-width: 0;
      }
      .vg-row-between {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: 10px;
        flex-wrap: wrap;
        min-width: 0;
      }
      .vg-section-title {
        font-size: 11.5px;
        font-weight: 700;
        letter-spacing: 0.06em;
        text-transform: uppercase;
        opacity: 0.72;
      }
      .vg-badge {
        font-size: 12px;
        font-weight: 600;
        padding: 3px 10px;
        border-radius: 999px;
        background: color-mix(in srgb, var(--color-text, #fff) 10%, transparent);
        white-space: nowrap;
        flex-shrink: 0;
      }
      .vg-badge.primary { color: #34d399; }
      .vg-badge.light { color: #fbbf24; }
      .vg-badge.paused { opacity: 0.75; }
      .vg-muted {
        font-size: 12.5px;
        opacity: 0.78;
        min-width: 0;
      }
      .vg-bar-wrap {
        position: relative;
        height: 14px;
        border-radius: 7px;
        overflow: hidden;
        background: color-mix(in srgb, var(--color-text, #fff) 10%, transparent);
        border: 1px solid color-mix(in srgb, var(--color-text, #fff) 14%, transparent);
      }
      .vg-bar-ext {
        position: absolute;
        left: 0; top: 0; bottom: 0;
        transition: width 220ms ease;
      }
      .vg-bar-handy {
        position: absolute;
        top: 0; bottom: 0;
        background: #38bdf8;
        transition: left 220ms ease, width 220ms ease;
      }
      .vg-marker {
        position: absolute;
        top: 0; bottom: 0;
        width: 2px;
        z-index: 2;
      }
      .vg-legend {
        display: flex;
        flex-wrap: wrap;
        gap: 12px;
        font-size: 11.5px;
        opacity: 0.68;
      }
      .vg-legend-item {
        display: inline-flex;
        align-items: center;
        gap: 5px;
      }
      .vg-swatch {
        width: 8px;
        height: 8px;
        border-radius: 2px;
        display: inline-block;
      }
      .vg-grid-2 {
        display: grid;
        grid-template-columns: repeat(2, minmax(0, 1fr));
        gap: 10px 12px;
        min-width: 0;
      }
      @media (max-width: 560px) {
        .vg-grid-2 {
          grid-template-columns: minmax(0, 1fr);
        }
      }
      .vg-field {
        display: flex;
        flex-direction: column;
        gap: 4px;
        min-width: 0;
      }
      .vg-field label {
        font-size: 12px;
        opacity: 0.78;
        white-space: nowrap;
        overflow: hidden;
        text-overflow: ellipsis;
      }
      .vg-input,
      .vg-select {
        width: 100%;
        min-width: 0;
        max-width: 100%;
        border: 1px solid color-mix(in srgb, var(--color-text, #fff) 18%, transparent);
        background: var(--color-background, #18181b);
        color: var(--color-text, #f3f4f6);
        border-radius: 8px;
        padding: 6px 9px;
        font-size: 13px;
        outline: none;
        text-overflow: ellipsis;
      }
      .vg-input:focus,
      .vg-select:focus {
        border-color: var(--color-logo-primary, #faa2b6);
      }
      .vg-input:disabled {
        opacity: 0.45;
        cursor: not-allowed;
      }
      .vg-check {
        display: flex;
        align-items: center;
        gap: 8px;
        font-size: 13px;
        cursor: pointer;
        line-height: 1.35;
      }
      .vg-check input {
        width: 15px;
        height: 15px;
        flex-shrink: 0;
        accent-color: var(--color-logo-primary, #faa2b6);
        cursor: pointer;
      }
      .vg-btn-row {
        display: flex;
        flex-wrap: wrap;
        gap: 8px;
      }
      .vg-btn {
        border: 1px solid color-mix(in srgb, var(--color-text, #fff) 18%, transparent);
        background: color-mix(in srgb, var(--color-text, #fff) 7%, transparent);
        color: var(--color-text, #f3f4f6);
        border-radius: 8px;
        padding: 6px 11px;
        font-size: 12.5px;
        font-weight: 500;
        cursor: pointer;
        white-space: nowrap;
      }
      .vg-btn:hover {
        background: color-mix(in srgb, var(--color-text, #fff) 14%, transparent);
      }
      .vg-btn:disabled {
        opacity: 0.5;
        cursor: wait;
      }
      .vg-footer-row {
        display: flex;
        align-items: center;
        justify-content: space-between;
        padding: 2px 2px 0;
      }
      .vg-log {
        font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
        font-size: 11.5px;
        line-height: 1.45;
        max-height: 130px;
        overflow-y: auto;
        padding: 8px 10px;
        border-radius: 8px;
        background: color-mix(in srgb, var(--color-background, #111) 70%, black 30%);
        border: 1px solid color-mix(in srgb, var(--color-text, #fff) 10%, transparent);
        white-space: pre-wrap;
        word-break: break-word;
        opacity: 0.88;
      }
      .vg-icon-wrap {
        position: relative;
        width: 24px;
        height: 24px;
        flex-shrink: 0;
        display: inline-flex;
        align-items: center;
        justify-content: center;
      }
      .vg-dot {
        position: absolute;
        right: -2px;
        bottom: -1px;
        width: 8px;
        height: 8px;
        border-radius: 999px;
        border: 1.5px solid var(--color-background, #18181b);
        background: #34d399;
      }
    `;
    document.head.appendChild(style);
  }

  function setPluginActive(active) {
    state.active = active;
    const { navList, reactContent } = findLayoutNodes();
    const navItem = document.getElementById("handy-vram-guard-nav");
    const panel = document.getElementById("handy-vram-guard-panel");

    if (navList) {
      for (const child of navList.children) {
        if (child.id === "handy-vram-guard-nav") {
          child.className = active
            ? "flex gap-2 items-center p-2 w-full rounded-lg cursor-pointer transition-colors bg-logo-primary/80"
            : "flex gap-2 items-center p-2 w-full rounded-lg cursor-pointer transition-colors hover:bg-line hover:opacity-100 opacity-85";
        } else if (active) {
          child.dataset.vgWasActive = child.classList.contains("bg-logo-primary/80") ? "1" : "";
          child.classList.remove("bg-logo-primary/80");
        } else if (child.dataset.vgWasActive === "1") {
          child.classList.add("bg-logo-primary/80");
          child.dataset.vgWasActive = "";
        }
      }
    }

    if (reactContent) {
      reactContent.style.display = active ? "none" : "";
    }
    if (panel) {
      panel.classList.toggle("vg-visible", active);
    }
    if (navItem && active) {
      syncConfigToPanel();
      updateTelemetryUi();
    }
  }

  function buildPanel(scrollContainer) {
    if (document.getElementById("handy-vram-guard-panel")) return;
    const panel = document.createElement("div");
    panel.id = "handy-vram-guard-panel";
    panel.innerHTML = `
      <div class="vg-header">
        <div class="vg-header-title">VRAM Guard</div>
        <div class="vg-header-sub">Automatically switches Handy to a smaller speech model when a heavy game uses your GPU memory, then switches back when you're done.</div>
      </div>

      <div class="vg-card">
        <div class="vg-row-between">
          <div style="min-width:0;">
            <div class="vg-section-title">Live GPU Status</div>
            <div id="vg-gpu-label" class="vg-muted" style="margin-top:2px;">Detecting GPU...</div>
          </div>
          <span id="vg-status-badge" class="vg-badge primary">Detecting GPU...</span>
        </div>
        <div class="vg-bar-wrap">
          <div id="vg-bar-ext" class="vg-bar-ext" style="width:0%;background:#10b981;"></div>
          <div id="vg-bar-handy" class="vg-bar-handy" style="left:0%;width:0%;"></div>
          <div id="vg-marker-low" class="vg-marker" style="left:55%;background:#6ee7b7;"></div>
          <div id="vg-marker-high" class="vg-marker" style="left:75%;background:#fca5a5;"></div>
        </div>
        <div class="vg-legend">
          <span class="vg-legend-item"><span class="vg-swatch" style="background:#10b981;"></span>Games &amp; Apps</span>
          <span class="vg-legend-item"><span class="vg-swatch" style="background:#38bdf8;"></span>Handy</span>
          <span class="vg-legend-item"><span class="vg-swatch" style="background:#6ee7b7;"></span>Restore</span>
          <span class="vg-legend-item"><span class="vg-swatch" style="background:#fca5a5;"></span>Switch Trigger</span>
        </div>
        <div class="vg-row-between">
          <div id="vg-vram-text" class="vg-muted">VRAM: -- / -- MB</div>
          <div id="vg-active-model" class="vg-muted">Active model: --</div>
        </div>
        <div class="vg-btn-row">
          <button id="vg-btn-pause" type="button" class="vg-btn">Pause</button>
          <button id="vg-btn-primary" type="button" class="vg-btn">Use Normal Model</button>
          <button id="vg-btn-light" type="button" class="vg-btn">Use Light Model</button>
          <button id="vg-btn-refresh" type="button" class="vg-btn">Refresh Models</button>
        </div>
      </div>

      <div class="vg-card">
        <div class="vg-section-title">Speech Models</div>
        <label class="vg-check">
          <input id="vg-enabled" type="checkbox" />
          <span>Enable automatic VRAM-based model switching</span>
        </label>
        <div class="vg-grid-2">
          <div class="vg-field">
            <label for="vg-primary-model">Normal Model (Desktop &amp; Light Games)</label>
            <select id="vg-primary-model" class="vg-select"></select>
          </div>
          <div class="vg-field">
            <label for="vg-light-model">Light Model (Heavy 3D Games)</label>
            <select id="vg-light-model" class="vg-select"></select>
          </div>
          <div class="vg-field">
            <label for="vg-light-accel">Light Model Device</label>
            <select id="vg-light-accel" class="vg-select">
              <option value="keep">Keep Handy setting</option>
              <option value="cpu">Force CPU (0 MB VRAM)</option>
              <option value="auto">Auto</option>
              <option value="gpu">GPU</option>
            </select>
          </div>
          <div class="vg-field">
            <label for="vg-gpu-select">Monitored GPU</label>
            <select id="vg-gpu-select" class="vg-select"></select>
          </div>
        </div>
      </div>

      <div class="vg-card">
        <div class="vg-section-title">Switching Rules</div>
        <div class="vg-grid-2">
          <div class="vg-field">
            <label for="vg-threshold-mode">Measure VRAM By</label>
            <select id="vg-threshold-mode" class="vg-select">
              <option value="UsedPercent">VRAM Used (%)</option>
              <option value="FreeMb">VRAM Free (MB)</option>
              <option value="UsedMb">VRAM Used (MB)</option>
            </select>
          </div>
          <div class="vg-field">
            <label for="vg-poll-secs">Check Every (sec)</label>
            <input id="vg-poll-secs" type="number" min="1" max="30" class="vg-input" />
          </div>
          <div class="vg-field">
            <label id="vg-high-label" for="vg-high-val">Switch to Light at &gt;= (%)</label>
            <input id="vg-high-val" type="number" min="1" max="262144" class="vg-input" />
          </div>
          <div class="vg-field">
            <label for="vg-light-delay">Wait Before Switching (sec)</label>
            <input id="vg-light-delay" type="number" min="1" max="120" class="vg-input" />
          </div>
          <div class="vg-field">
            <label id="vg-low-label" for="vg-low-val">Switch Back to Normal at &lt;= (%)</label>
            <input id="vg-low-val" type="number" min="0" max="262144" class="vg-input" />
          </div>
          <div class="vg-field">
            <label for="vg-primary-delay">Wait Before Restoring (sec)</label>
            <input id="vg-primary-delay" type="number" min="1" max="300" class="vg-input" />
          </div>
        </div>
        <label class="vg-check">
          <input id="vg-auto-back" type="checkbox" />
          <span>Automatically switch back to Normal model when VRAM frees up</span>
        </label>
        <label class="vg-check">
          <input id="vg-exclude-handy" type="checkbox" />
          <span>Ignore Handy's own VRAM usage (prevents switch-loop flapping)</span>
        </label>
      </div>

      <div class="vg-footer-row">
        <label class="vg-check">
          <input id="vg-debug-toggle" type="checkbox" />
          <span class="vg-muted">Show debug log</span>
        </label>
      </div>

      <div id="vg-log-card" class="vg-card" style="display:none;">
        <div class="vg-section-title">Debug Log</div>
        <div id="vg-log-box" class="vg-log">Waiting for debug events...</div>
      </div>
    `;
    scrollContainer.appendChild(panel);

    const saveInputs = () => {
      const cfg = readConfigFromPanel();
      if (!cfg) return;
      state.config = cfg;
      updateThresholdLabels(cfg.threshold_mode);
      document.getElementById("vg-low-val").disabled = !cfg.auto_switch_back;
      document.getElementById("vg-primary-delay").disabled = !cfg.auto_switch_back;
      document.getElementById("vg-log-card").style.display = cfg.debug_logging ? "flex" : "none";
      emit({ type: "saveConfig", config: cfg });
    };

    document.getElementById("vg-threshold-mode").addEventListener("change", () => {
      const mode = document.getElementById("vg-threshold-mode").value;
      const totalMb = (state.telemetry && state.telemetry.total_mb > 0) ? state.telemetry.total_mb : 8192;
      const highEl = document.getElementById("vg-high-val");
      const lowEl = document.getElementById("vg-low-val");
      if (mode === "UsedPercent") {
        highEl.value = "75";
        lowEl.value = "55";
      } else if (mode === "FreeMb") {
        highEl.value = String(totalMb < 6000 ? Math.round(totalMb * 0.25) : 2048);
        lowEl.value = String(totalMb < 6000 ? Math.round(totalMb * 0.45) : 3584);
      } else {
        highEl.value = String(Math.round(totalMb * 0.75));
        lowEl.value = String(Math.round(totalMb * 0.55));
      }
      saveInputs();
    });

    for (const id of [
      "vg-enabled", "vg-primary-model", "vg-light-model", "vg-light-accel",
      "vg-gpu-select", "vg-poll-secs", "vg-high-val", "vg-light-delay",
      "vg-low-val", "vg-primary-delay", "vg-auto-back", "vg-exclude-handy", "vg-debug-toggle"
    ]) {
      document.getElementById(id).addEventListener("change", saveInputs);
    }

    document.getElementById("vg-btn-pause").addEventListener("click", () => emit({ type: "togglePause" }));
    document.getElementById("vg-btn-primary").addEventListener("click", () => emit({ type: "forceSwitch", targetMode: "Primary" }));
    document.getElementById("vg-btn-light").addEventListener("click", () => emit({ type: "forceSwitch", targetMode: "Light" }));
    document.getElementById("vg-btn-refresh").addEventListener("click", () => window.__handyVramPluginInitData());

    renderModelOptions();
    renderGpuOptions();
    syncConfigToPanel();
    updateTelemetryUi();
  }

  function renderModelOptions() {
    const pSel = document.getElementById("vg-primary-model");
    const lSel = document.getElementById("vg-light-model");
    if (!pSel || !lSel) return;

    const pCur = (state.config && state.config.primary_model_id) || pSel.value;
    const lCur = (state.config && state.config.light_model_id) || lSel.value;

    pSel.innerHTML = "";
    lSel.innerHTML = "";
    for (const m of state.models) {
      const label = m.size_mb > 0 ? `${m.name} (${m.size_mb} MB)` : m.name;
      const opt1 = document.createElement("option");
      opt1.value = m.id;
      opt1.textContent = label;
      pSel.appendChild(opt1);

      const opt2 = document.createElement("option");
      opt2.value = m.id;
      opt2.textContent = label;
      lSel.appendChild(opt2);
    }

    if (pCur) pSel.value = pCur;
    if (lCur) lSel.value = lCur;
  }

  function renderGpuOptions() {
    const gSel = document.getElementById("vg-gpu-select");
    if (!gSel) return;
    const showProvider = !!(state.config && state.config.debug_logging);
    gSel.innerHTML = "";
    for (const g of state.gpus) {
      const opt = document.createElement("option");
      opt.value = String(g.index);
      opt.textContent = showProvider ? `${g.name} [${g.provider}]` : g.name;
      gSel.appendChild(opt);
    }
    if (state.config) {
      gSel.value = String(state.config.gpu_index || 0);
    }
  }

  function updateThresholdLabels(mode) {
    const hLbl = document.getElementById("vg-high-label");
    const lLbl = document.getElementById("vg-low-label");
    if (!hLbl || !lLbl) return;
    if (mode === "FreeMb") {
      hLbl.textContent = "Switch to Light if Free <= (MB)";
      lLbl.textContent = "Switch Back to Normal if Free >= (MB)";
    } else if (mode === "UsedMb") {
      hLbl.textContent = "Switch to Light at >= (MB)";
      lLbl.textContent = "Switch Back to Normal at <= (MB)";
    } else {
      hLbl.textContent = "Switch to Light at >= (%)";
      lLbl.textContent = "Switch Back to Normal at <= (%)";
    }
  }

  function syncConfigToPanel() {
    const cfg = state.config;
    if (!cfg || !document.getElementById("vg-enabled")) return;

    document.getElementById("vg-enabled").checked = !!cfg.enabled;
    if (cfg.primary_model_id) document.getElementById("vg-primary-model").value = cfg.primary_model_id;
    if (cfg.light_model_id) document.getElementById("vg-light-model").value = cfg.light_model_id;
    document.getElementById("vg-light-accel").value = cfg.light_mode_accelerator || "keep";
    document.getElementById("vg-gpu-select").value = String(cfg.gpu_index || 0);
    document.getElementById("vg-threshold-mode").value = cfg.threshold_mode || "UsedPercent";
    updateThresholdLabels(cfg.threshold_mode || "UsedPercent");
    document.getElementById("vg-poll-secs").value = String(cfg.poll_interval_secs || 2);
    document.getElementById("vg-high-val").value = String(Math.round(cfg.high_threshold));
    document.getElementById("vg-low-val").value = String(Math.round(cfg.low_threshold));
    document.getElementById("vg-light-delay").value = String(cfg.switch_to_light_delay_secs || 5);
    document.getElementById("vg-primary-delay").value = String(cfg.switch_to_primary_delay_secs || 10);
    document.getElementById("vg-auto-back").checked = !!cfg.auto_switch_back;
    document.getElementById("vg-exclude-handy").checked = !!cfg.exclude_handy_vram;
    document.getElementById("vg-debug-toggle").checked = !!cfg.debug_logging;
    document.getElementById("vg-low-val").disabled = !cfg.auto_switch_back;
    document.getElementById("vg-primary-delay").disabled = !cfg.auto_switch_back;
    document.getElementById("vg-log-card").style.display = cfg.debug_logging ? "flex" : "none";
  }

  function readConfigFromPanel() {
    if (!state.config) return null;
    const num = (id, fallback) => {
      const v = Number(document.getElementById(id).value);
      return Number.isFinite(v) ? v : fallback;
    };
    return {
      ...state.config,
      enabled: document.getElementById("vg-enabled").checked,
      primary_model_id: document.getElementById("vg-primary-model").value || state.config.primary_model_id,
      light_model_id: document.getElementById("vg-light-model").value || state.config.light_model_id,
      light_mode_accelerator: document.getElementById("vg-light-accel").value || "keep",
      gpu_index: Math.max(0, Math.floor(num("vg-gpu-select", 0))),
      threshold_mode: document.getElementById("vg-threshold-mode").value || "UsedPercent",
      poll_interval_secs: Math.max(1, Math.floor(num("vg-poll-secs", 2))),
      high_threshold: num("vg-high-val", 75),
      low_threshold: num("vg-low-val", 55),
      switch_to_light_delay_secs: Math.max(1, Math.floor(num("vg-light-delay", 5))),
      switch_to_primary_delay_secs: Math.max(1, Math.floor(num("vg-primary-delay", 10))),
      auto_switch_back: document.getElementById("vg-auto-back").checked,
      exclude_handy_vram: document.getElementById("vg-exclude-handy").checked,
      debug_logging: document.getElementById("vg-debug-toggle").checked
    };
  }

  function updateNavDot() {
    const dot = document.getElementById("vg-nav-dot");
    if (!dot || !state.telemetry) return;
    if (state.telemetry.paused || (state.config && !state.config.enabled)) {
      dot.style.background = "#94a3b8";
    } else if (state.telemetry.current_mode === "Light") {
      dot.style.background = "#fbbf24";
    } else {
      dot.style.background = "#34d399";
    }
  }

  function updateTelemetryUi() {
    const t = state.telemetry;
    const cfg = state.config;
    if (!t || !document.getElementById("vg-gpu-label")) return;

    const showDebug = !!(cfg && cfg.debug_logging);
    document.getElementById("vg-gpu-label").textContent = showDebug
      ? `${t.gpu_name} (${t.provider})`
      : t.gpu_name;

    const badge = document.getElementById("vg-status-badge");
    badge.textContent = state.switching ? "Switching…" : (t.status_text || "");
    badge.className = "vg-badge " + (t.paused || (cfg && !cfg.enabled)
      ? "paused"
      : (t.current_mode === "Light" ? "light" : "primary"));

    const pauseBtn = document.getElementById("vg-btn-pause");
    if (pauseBtn) pauseBtn.textContent = t.paused ? "Resume" : "Pause";
    const pBtn = document.getElementById("vg-btn-primary");
    const lBtn = document.getElementById("vg-btn-light");
    if (pBtn) pBtn.disabled = state.switching;
    if (lBtn) lBtn.disabled = state.switching;

    const total = t.total_mb > 0 ? t.total_mb : 1;
    const extMb = Math.max(0, t.used_mb - t.handy_used_mb);
    const extPct = Math.min(100, Math.max(0, (extMb / total) * 100));
    const handyPct = Math.min(100 - extPct, Math.max(0, (t.handy_used_mb / total) * 100));

    const toRatioPct = (val) => {
      if (!cfg) return 75;
      if (cfg.threshold_mode === "UsedPercent") return Math.min(100, Math.max(0, val));
      if (cfg.threshold_mode === "UsedMb") return Math.min(100, Math.max(0, (val / total) * 100));
      return Math.min(100, Math.max(0, (1 - val / total) * 100));
    };

    const lowPct = cfg ? toRatioPct(cfg.low_threshold) : 55;
    const highPct = cfg ? toRatioPct(cfg.high_threshold) : 75;

    const barExt = document.getElementById("vg-bar-ext");
    barExt.style.width = `${extPct.toFixed(1)}%`;
    barExt.style.background = t.effective_used_pct >= highPct
      ? "#ef4444"
      : (t.effective_used_pct >= lowPct ? "#f59e0b" : "#10b981");

    const barHandy = document.getElementById("vg-bar-handy");
    barHandy.style.left = `${extPct.toFixed(1)}%`;
    barHandy.style.width = `${handyPct.toFixed(1)}%`;

    document.getElementById("vg-marker-low").style.left = `${lowPct.toFixed(1)}%`;
    document.getElementById("vg-marker-high").style.left = `${highPct.toFixed(1)}%`;

    const fmtMb = (n) => Math.round(n).toLocaleString();
    document.getElementById("vg-vram-text").textContent =
      `Used: ${fmtMb(t.effective_used_mb)} / ${fmtMb(t.total_mb)} MB (${t.effective_used_pct.toFixed(1)}%) · Free: ${fmtMb(t.effective_free_mb)} MB · Handy: ${fmtMb(t.handy_used_mb)} MB`;

    const modelObj = state.models.find((m) => m.id === t.active_model_id);
    const modelLabel = modelObj ? `${modelObj.name} (${modelObj.size_mb} MB)` : (t.active_model_id || "--");
    document.getElementById("vg-active-model").textContent = `Active: ${modelLabel}`;

    const logBox = document.getElementById("vg-log-box");
    if (logBox && showDebug) {
      logBox.textContent = state.logs.length > 0 ? state.logs.join("\n") : "Debug logging enabled. No events recorded yet.";
      logBox.scrollTop = logBox.scrollHeight;
    }
  }

  function injectIfReady() {
    const { navList, scrollContainer } = findLayoutNodes();
    if (!navList || !scrollContainer) return;
    ensureStyles();
    buildPanel(scrollContainer);

    if (!navList.dataset.vgBound) {
      navList.dataset.vgBound = "1";
      navList.addEventListener("click", (e) => {
        const nav = document.getElementById("handy-vram-guard-nav");
        if (nav && !nav.contains(e.target) && state.active) {
          setPluginActive(false);
        }
      }, true);
    }

    if (!document.getElementById("handy-vram-guard-nav")) {
      const item = document.createElement("div");
      item.id = "handy-vram-guard-nav";
      item.className = "flex gap-2 items-center p-2 w-full rounded-lg cursor-pointer transition-colors hover:bg-line hover:opacity-100 opacity-85";
      item.innerHTML = `
        <span class="vg-icon-wrap">
          <svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" class="shrink-0">
            <rect x="3" y="5" width="18" height="12" rx="2"></rect>
            <path d="M7 17v2"></path>
            <path d="M12 17v2"></path>
            <path d="M17 17v2"></path>
            <path d="M7 11h2l1.5-2.5L12 13l1.5-2h3.5"></path>
          </svg>
          <span id="vg-nav-dot" class="vg-dot"></span>
        </span>
        <p class="text-sm font-medium truncate" title="VRAM Guard">VRAM Guard</p>
      `;
      item.addEventListener("click", (e) => {
        e.stopPropagation();
        setPluginActive(true);
      });

      const children = Array.from(navList.children);
      if (children.length > 1) {
        navList.insertBefore(item, children[children.length - 1]);
      } else {
        navList.appendChild(item);
      }
      updateNavDot();
    }
  }

  const observer = new MutationObserver(() => injectIfReady());
  if (document.documentElement) {
    observer.observe(document.documentElement, { childList: true, subtree: true });
  }
  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", () => {
      injectIfReady();
      window.__handyVramPluginInitData();
    });
  } else {
    injectIfReady();
    window.__handyVramPluginInitData();
  }
})();
