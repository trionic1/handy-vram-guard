pub mod cdp;
pub mod state;
pub mod vram;
pub mod wts_proxy;

use cdp::{CdpClient, CdpMessage};
use serde_json::{json, Value};
use state::{GuardMode, PluginConfig, SwitchAction, SwitchStateMachine, VramSnapshot};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use vram::{GpuEntry, VramMonitor};

const PLUGIN_UI_JS: &str = include_str!("plugin_ui.js");
const DLL_PROCESS_ATTACH: u32 = 1;

static CDP_PORT: AtomicU16 = AtomicU16::new(0);

extern "system" {
    fn DisableThreadLibraryCalls(hLibModule: *mut c_void) -> i32;
    fn GetCommandLineW() -> *const u16;
    fn GetModuleFileNameW(hModule: *mut c_void, lpFilename: *mut u16, nSize: u32) -> u32;
    fn GetCurrentProcessId() -> u32;
    fn SetEnvironmentVariableW(lpName: *const u16, lpValue: *const u16) -> i32;
    fn GetEnvironmentVariableW(lpName: *const u16, lpBuffer: *mut u16, nSize: u32) -> u32;
    fn CreateThread(
        lpThreadAttributes: *const c_void,
        dwStackSize: usize,
        lpStartAddress: Option<unsafe extern "system" fn(*mut c_void) -> u32>,
        lpParameter: *mut c_void,
        dwCreationFlags: u32,
        lpThreadId: *mut u32,
    ) -> *mut c_void;
    fn CloseHandle(hObject: *mut c_void) -> i32;
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hinst_dll: *mut c_void,
    fdw_reason: u32,
    _lpv_reserved: *mut c_void,
) -> i32 {
    if fdw_reason == DLL_PROCESS_ATTACH {
        DisableThreadLibraryCalls(hinst_dll);

        if should_skip_process() {
            return 1;
        }

        let pid = GetCurrentProcessId();
        let port = 19200u16 + ((pid % 700) as u16);
        CDP_PORT.store(port, Ordering::SeqCst);

        set_webview2_debug_port(port);

        let handle = CreateThread(
            std::ptr::null(),
            0,
            Some(plugin_thread_entry),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
        );
        if !handle.is_null() {
            CloseHandle(handle);
        }
    }
    1
}

unsafe fn should_skip_process() -> bool {
    let mut mod_buf = [0u16; 520];
    let mod_len = GetModuleFileNameW(std::ptr::null_mut(), mod_buf.as_mut_ptr(), mod_buf.len() as u32) as usize;
    if mod_len > 0 && mod_len < mod_buf.len() {
        let exe_path = String::from_utf16_lossy(&mod_buf[..mod_len]).to_ascii_lowercase();
        let file_name = exe_path.rsplit(['\\', '/']).next().unwrap_or("");
        if file_name != "handy.exe" {
            return true;
        }
    }

    let cmd_ptr = GetCommandLineW();
    if cmd_ptr.is_null() {
        return false;
    }
    let mut len = 0usize;
    while *cmd_ptr.add(len) != 0 && len < 4096 {
        len += 1;
    }
    let cmd = String::from_utf16_lossy(std::slice::from_raw_parts(cmd_ptr, len)).to_ascii_lowercase();
    for flag in [
        "--transcribe-worker",
        "--list-models",
        "--list-devices",
        "--transcribe-file",
        "--help",
        "--toggle-transcription",
        "--toggle-post-process",
        "--cancel",
    ] {
        if cmd.contains(flag) {
            return true;
        }
    }
    false
}

unsafe fn set_webview2_debug_port(port: u16) {
    let key: Vec<u16> = "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS\0".encode_utf16().collect();
    let mut buf = [0u16; 1024];
    let existing_len = GetEnvironmentVariableW(key.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) as usize;
    let mut val = if existing_len > 0 && existing_len < buf.len() {
        String::from_utf16_lossy(&buf[..existing_len])
    } else {
        String::new()
    };

    if !val.contains("--remote-debugging-port") {
        if !val.is_empty() && !val.ends_with(' ') {
            val.push(' ');
        }
        val.push_str(&format!("--remote-debugging-port={port}"));
    }

    let mut val_utf16: Vec<u16> = val.encode_utf16().collect();
    val_utf16.push(0);
    SetEnvironmentVariableW(key.as_ptr(), val_utf16.as_ptr());
}

unsafe extern "system" fn plugin_thread_entry(_param: *mut c_void) -> u32 {
    run_plugin_loop();
    0
}

struct Logger {
    enabled: bool,
    path: Option<PathBuf>,
    recent: VecDeque<String>,
}

impl Logger {
    fn new(enabled: bool) -> Self {
        let path = std::env::var_os("LOCALAPPDATA").map(|local| {
            PathBuf::from(local)
                .join("com.pais.handy")
                .join("logs")
                .join("vram_guard.log")
        });
        Self {
            enabled,
            path,
            recent: VecDeque::with_capacity(50),
        }
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.recent.clear();
        }
    }

    fn log(&mut self, msg: &str) {
        if !self.enabled {
            return;
        }
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let h = (secs / 3600) % 24;
        let m = (secs / 60) % 60;
        let s = secs % 60;
        let line = format!("[{h:02}:{m:02}:{s:02}] {msg}");

        if self.recent.len() >= 40 {
            self.recent.pop_front();
        }
        self.recent.push_back(line.clone());

        if let Some(ref p) = self.path {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
                let _ = writeln!(f, "{line}");
            }
        }
    }

    fn lines(&self) -> Vec<String> {
        if !self.enabled {
            return Vec::new();
        }
        self.recent.iter().cloned().collect()
    }
}

struct RuntimeState {
    cfg: PluginConfig,
    cfg_path: Option<PathBuf>,
    sm: SwitchStateMachine,
    vram: VramMonitor,
    gpus: Vec<GpuEntry>,
    active_model_id: String,
    active_accelerator: String,
    last_snap: Option<VramSnapshot>,
    last_status_text: String,
    switch_in_flight: Option<(GuardMode, Instant)>,
    logger: Logger,
}

fn run_plugin_loop() {
    let loaded_cfg = PluginConfig::default_path()
        .map(|p| PluginConfig::load_from(&p))
        .unwrap_or_default();
    let debug_enabled = loaded_cfg.debug_logging;

    let mut rt = RuntimeState {
        cfg_path: PluginConfig::default_path(),
        cfg: loaded_cfg,
        sm: SwitchStateMachine::new(),
        vram: VramMonitor::new(),
        gpus: Vec::new(),
        active_model_id: String::new(),
        active_accelerator: "auto".to_string(),
        last_snap: None,
        last_status_text: "Detecting GPU...".to_string(),
        switch_in_flight: None,
        logger: Logger::new(debug_enabled),
    };

    let port = CDP_PORT.load(Ordering::SeqCst);
    rt.gpus = rt.vram.list_gpus();
    rt.logger.log(&format!(
        "VRAM Guard plugin attached (CDP port {port}, GPUs detected: {})",
        rt.gpus.len()
    ));

    loop {
        let target = match wait_for_cdp_target(port, &mut rt.logger) {
            Some(t) => t,
            None => {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
        };

        rt.logger.log(&format!("Connecting to Handy UI: {} ({})", target.title, target.url));
        let mut client = match CdpClient::connect(&target.ws_url) {
            Ok(c) => c,
            Err(e) => {
                rt.logger.log(&format!("CDP connect failed: {e}"));
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
        };

        if let Err(e) = setup_cdp_session(&mut client) {
            rt.logger.log(&format!("CDP setup failed: {e}"));
            std::thread::sleep(Duration::from_secs(1));
            continue;
        }
        rt.logger.log("Injected VRAM Guard tab into Handy Settings UI.");

        let mut last_poll = Instant::now() - Duration::from_secs(60);
        let mut logged_first_sample = false;
        let mut last_pending_target: Option<GuardMode> = None;

        loop {
            // Drain incoming CDP messages (120ms socket timeout acts as tick sleep).
            match client.poll_message() {
                Ok(Some(CdpMessage::BindingCalled { name, payload })) if name == "__handyVramPluginEmit" => {
                    handle_ui_event(&mut client, &mut rt, &payload);
                    let _ = push_state_to_ui(&mut client, &rt);
                }
                Ok(Some(_)) => {}
                Ok(None) => {}
                Err(e) => {
                    rt.logger.log(&format!("CDP connection lost: {e}"));
                    rt.switch_in_flight = None;
                    break;
                }
            }

            // Clear stale switch_in_flight after 20s just in case.
            if let Some((_, started)) = rt.switch_in_flight {
                if started.elapsed() > Duration::from_secs(20) {
                    rt.logger.log("Switch timed out; clearing in-flight guard.");
                    rt.switch_in_flight = None;
                }
            }

            let poll_every = Duration::from_secs(rt.cfg.poll_interval_secs.clamp(1, 30));
            if last_poll.elapsed() >= poll_every {
                last_poll = Instant::now();
                let snap = rt.vram.sample(rt.cfg.gpu_index, rt.cfg.exclude_handy_vram);

                if !logged_first_sample && snap.total_mb > 0.0 {
                    logged_first_sample = true;
                    rt.logger.log(&format!(
                        "GPU: {} ({}) {:.0}/{:.0} MB (Handy: {:.0} MB, Eff: {:.1}% / {:.0} MB free)",
                        snap.gpu_name,
                        snap.provider,
                        snap.used_mb,
                        snap.total_mb,
                        snap.handy_used_mb,
                        snap.effective_used_pct,
                        snap.effective_free_mb
                    ));
                }

                let decision = rt.sm.evaluate(&snap, &rt.cfg, Instant::now());
                if decision.pending_secs.is_some() && rt.sm.pending_target != last_pending_target {
                    last_pending_target = rt.sm.pending_target;
                    rt.logger.log(&format!(
                        "{} (Eff={:.1}%, Free={:.0} MB)",
                        decision.status_text, snap.effective_used_pct, snap.effective_free_mb
                    ));
                } else if decision.pending_secs.is_none() {
                    last_pending_target = None;
                }

                rt.last_status_text = decision.status_text.clone();
                rt.last_snap = Some(snap);

                if rt.switch_in_flight.is_none() {
                    match decision.action {
                        SwitchAction::SwitchToLight => {
                            trigger_live_switch(&mut client, &mut rt, GuardMode::Light, false);
                        }
                        SwitchAction::SwitchToPrimary => {
                            trigger_live_switch(&mut client, &mut rt, GuardMode::Primary, false);
                        }
                        SwitchAction::None => {}
                    }
                }

                if let Err(e) = push_state_to_ui(&mut client, &rt) {
                    rt.logger.log(&format!("Failed pushing UI state: {e}"));
                    break;
                }
            }
        }

        std::thread::sleep(Duration::from_secs(1));
    }
}

fn wait_for_cdp_target(port: u16, logger: &mut Logger) -> Option<cdp::CdpTarget> {
    for attempt in 0..100 {
        if let Ok(Some(target)) = cdp::discover_main_target(port) {
            return Some(target);
        }
        if attempt == 20 {
            logger.log("Waiting for Handy WebView2 debug target...");
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    None
}

fn setup_cdp_session(client: &mut CdpClient) -> std::io::Result<()> {
    let t = Duration::from_secs(3);
    client.send_and_wait("Runtime.enable", json!({}), t)?;
    client.send_and_wait("Runtime.addBinding", json!({ "name": "__handyVramPluginEmit" }), t)?;
    let _ = client.send_and_wait("Page.enable", json!({}), t);
    let _ = client.send_and_wait(
        "Page.addScriptToExecuteOnNewDocument",
        json!({ "source": PLUGIN_UI_JS }),
        t,
    );
    client.send_and_wait(
        "Runtime.evaluate",
        json!({ "expression": PLUGIN_UI_JS, "awaitPromise": false }),
        t,
    )?;
    Ok(())
}

fn handle_ui_event(client: &mut CdpClient, rt: &mut RuntimeState, raw: &str) {
    let Ok(val) = serde_json::from_str::<Value>(raw) else {
        return;
    };
    let ev_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match ev_type {
        "initData" => {
            let selected = val.get("selected_model").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let accel = val.get("transcribe_accelerator").and_then(|v| v.as_str()).unwrap_or("auto").to_string();
            rt.active_model_id = selected.clone();
            rt.active_accelerator = accel;

            let mut changed = false;
            if rt.cfg.primary_model_id.is_empty() && !selected.is_empty() {
                rt.cfg.primary_model_id = selected.clone();
                changed = true;
            }
            if rt.cfg.light_model_id.is_empty() {
                if let Some(models) = val.get("models").and_then(|v| v.as_array()) {
                    let mut best: Option<(i64, String)> = None;
                    for m in models {
                        let id = m.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let size = m.get("size_mb").and_then(|v| v.as_i64()).unwrap_or(999999);
                        if !id.is_empty() && !id.eq_ignore_ascii_case(&rt.cfg.primary_model_id) {
                            if best.as_ref().map_or(true, |(bs, _)| size < *bs) {
                                best = Some((size, id.to_string()));
                            }
                        }
                    }
                    if let Some((_, light_id)) = best {
                        rt.cfg.light_model_id = light_id;
                        changed = true;
                    }
                }
            }

            if changed {
                if let Some(ref p) = rt.cfg_path {
                    let _ = rt.cfg.save_to(p);
                }
                rt.logger.log(&format!(
                    "Auto-configured Primary='{}', Light='{}'",
                    rt.cfg.primary_model_id, rt.cfg.light_model_id
                ));
            }

            rt.sm.sync_external_model(&rt.active_model_id, &rt.cfg);
            rt.logger.log(&format!(
                "Handy active model: '{}' (accel: {})",
                rt.active_model_id, rt.active_accelerator
            ));
        }
        "saveConfig" => {
            if let Some(cfg_val) = val.get("config") {
                if let Ok(mut parsed) = serde_json::from_value::<PluginConfig>(cfg_val.clone()) {
                    let was_debug = rt.cfg.debug_logging;
                    parsed.clamp();
                    rt.cfg = parsed;
                    if let Some(ref p) = rt.cfg_path {
                        let _ = rt.cfg.save_to(p);
                    }
                    rt.logger.set_enabled(rt.cfg.debug_logging);
                    if rt.cfg.debug_logging && !was_debug {
                        if let Some(ref snap) = rt.last_snap {
                            rt.logger.log(&format!(
                                "Debug log enabled. GPU: {} ({}) {:.0}/{:.0} MB | Handy: {:.0} MB | Active: '{}'",
                                snap.gpu_name, snap.provider, snap.used_mb, snap.total_mb, snap.handy_used_mb, rt.active_model_id
                            ));
                        } else {
                            rt.logger.log("Debug log enabled.");
                        }
                    } else {
                        rt.logger.log("Settings saved.");
                    }
                    rt.sm.reset_pending();
                    rt.sm.sync_external_model(&rt.active_model_id, &rt.cfg);
                }
            }
        }
        "togglePause" => {
            rt.sm.is_paused = !rt.sm.is_paused;
            rt.sm.reset_pending();
            rt.logger.log(if rt.sm.is_paused {
                "Auto-switching paused."
            } else {
                "Auto-switching resumed."
            });
        }
        "forceSwitch" => {
            if rt.switch_in_flight.is_none() {
                let target = match val.get("targetMode").and_then(|v| v.as_str()) {
                    Some("Light") => GuardMode::Light,
                    _ => GuardMode::Primary,
                };
                trigger_live_switch(client, rt, target, true);
            }
        }
        "switchResult" => {
            let ok = val.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
            let target = match val.get("targetMode").and_then(|v| v.as_str()) {
                Some("Light") => GuardMode::Light,
                _ => GuardMode::Primary,
            };
            let model_id = val.get("modelId").and_then(|v| v.as_str()).unwrap_or("");
            rt.switch_in_flight = None;

            if ok {
                rt.active_model_id = val
                    .get("activeModel")
                    .and_then(|v| v.as_str())
                    .unwrap_or(model_id)
                    .to_string();
                rt.active_accelerator = val
                    .get("accelerator")
                    .and_then(|v| v.as_str())
                    .unwrap_or(&rt.active_accelerator)
                    .to_string();
                rt.sm.notify_switch_completed(target);

                if target == GuardMode::Primary && rt.cfg.saved_primary_accelerator.is_some() {
                    rt.cfg.saved_primary_accelerator = None;
                    if let Some(ref p) = rt.cfg_path {
                        let _ = rt.cfg.save_to(p);
                    }
                }
                rt.logger.log(&format!(
                    "Live switch completed -> {target:?} ('{}', accel={})",
                    rt.active_model_id, rt.active_accelerator
                ));
            } else {
                let err = val.get("error").and_then(|v| v.as_str()).unwrap_or("unknown error");
                rt.sm.reset_pending();
                rt.logger.log(&format!("Live switch deferred/failed: {err}"));
            }
        }
        _ => {}
    }
}

fn trigger_live_switch(client: &mut CdpClient, rt: &mut RuntimeState, target: GuardMode, is_manual: bool) {
    let model_id = match target {
        GuardMode::Light => rt.cfg.light_model_id.clone(),
        GuardMode::Primary => rt.cfg.primary_model_id.clone(),
    };
    if model_id.is_empty() {
        return;
    }

    let mut accel_arg: Option<String> = None;
    if target == GuardMode::Light {
        if rt.cfg.light_mode_accelerator != "keep" {
            if rt.cfg.saved_primary_accelerator.is_none() {
                rt.cfg.saved_primary_accelerator = Some(rt.active_accelerator.clone());
                if let Some(ref p) = rt.cfg_path {
                    let _ = rt.cfg.save_to(p);
                }
            }
            accel_arg = Some(rt.cfg.light_mode_accelerator.clone());
        }
    } else if let Some(ref saved) = rt.cfg.saved_primary_accelerator {
        accel_arg = Some(saved.clone());
    }

    rt.switch_in_flight = Some((target, Instant::now()));
    let mode_str = match target {
        GuardMode::Light => "Light",
        GuardMode::Primary => "Primary",
    };
    rt.logger.log(&format!(
        "[{}] Triggering live switch -> {} ('{}')",
        if is_manual { "Manual" } else { "Auto" },
        mode_str,
        model_id
    ));

    let mode_json = serde_json::to_string(mode_str).unwrap_or_else(|_| "\"Primary\"".into());
    let model_json = serde_json::to_string(&model_id).unwrap_or_else(|_| "\"\"".into());
    let accel_json = serde_json::to_string(&accel_arg).unwrap_or_else(|_| "null".into());
    let expr = format!(
        "window.__handyVramPluginSwitch && window.__handyVramPluginSwitch({mode_json}, {model_json}, {accel_json});"
    );
    if let Err(e) = client.send_command("Runtime.evaluate", json!({ "expression": expr })) {
        rt.switch_in_flight = None;
        rt.logger.log(&format!("Failed sending live switch command: {e}"));
    }
}

fn push_state_to_ui(client: &mut CdpClient, rt: &RuntimeState) -> std::io::Result<()> {
    let gpus_json: Vec<Value> = rt
        .gpus
        .iter()
        .map(|g| json!({ "index": g.index, "name": g.name, "provider": g.provider }))
        .collect();

    let snap = rt.last_snap.as_ref();
    let payload = json!({
        "config": rt.cfg,
        "gpus": gpus_json,
        "logs": rt.logger.lines(),
        "telemetry": {
            "gpu_name": snap.map(|s| s.gpu_name.as_str()).unwrap_or("Detecting..."),
            "provider": snap.map(|s| s.provider.as_str()).unwrap_or("--"),
            "total_mb": snap.map(|s| s.total_mb).unwrap_or(0.0),
            "used_mb": snap.map(|s| s.used_mb).unwrap_or(0.0),
            "free_mb": snap.map(|s| s.free_mb).unwrap_or(0.0),
            "handy_used_mb": snap.map(|s| s.handy_used_mb).unwrap_or(0.0),
            "effective_used_mb": snap.map(|s| s.effective_used_mb).unwrap_or(0.0),
            "effective_free_mb": snap.map(|s| s.effective_free_mb).unwrap_or(0.0),
            "effective_used_pct": snap.map(|s| s.effective_used_pct).unwrap_or(0.0),
            "current_mode": match rt.sm.current_mode { GuardMode::Primary => "Primary", GuardMode::Light => "Light" },
            "paused": rt.sm.is_paused,
            "status_text": rt.last_status_text,
            "active_model_id": rt.active_model_id
        }
    });

    let expr = format!(
        "window.__handyVramPluginPushState && window.__handyVramPluginPushState({});",
        payload
    );
    client.send_command("Runtime.evaluate", json!({ "expression": expr }))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn wts_forwarding_resolves_real_system32_exports() {
        wts_proxy::wts_resolve_all();
        // index 51 = WTSRegisterSessionNotification, index 67 = WTSUnRegisterSessionNotification
        assert_ne!(wts_proxy::WTS_PTABLE[51].load(Ordering::Acquire), 0);
        assert_ne!(wts_proxy::WTS_PTABLE[67].load(Ordering::Acquire), 0);
    }

    #[test]
    fn vram_monitor_reads_live_gpu() {
        let mut mon = VramMonitor::new();
        let gpus = mon.list_gpus();
        assert!(!gpus.is_empty(), "expected at least one GPU");
        let snap = mon.sample(0, true);
        assert!(snap.total_mb > 0.0 && snap.total_mb.is_finite());
        assert!(snap.used_mb >= 0.0 && snap.used_mb.is_finite());
    }
}
