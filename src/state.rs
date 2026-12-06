use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThresholdMode {
    UsedPercent,
    FreeMb,
    UsedMb,
}

impl Default for ThresholdMode {
    fn default() -> Self {
        Self::UsedPercent
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GuardMode {
    Primary,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitchAction {
    None,
    SwitchToLight,
    SwitchToPrimary,
}

#[derive(Debug, Clone)]
pub struct VramSnapshot {
    pub gpu_name: String,
    pub provider: String,
    pub total_mb: f64,
    pub used_mb: f64,
    pub free_mb: f64,
    pub handy_used_mb: f64,
    pub effective_used_mb: f64,
    pub effective_free_mb: f64,
    pub effective_used_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginConfig {
    pub enabled: bool,
    pub primary_model_id: String,
    pub light_model_id: String,
    pub threshold_mode: ThresholdMode,
    pub high_threshold: f64,
    pub low_threshold: f64,
    pub auto_switch_back: bool,
    pub exclude_handy_vram: bool,
    pub switch_to_light_delay_secs: u64,
    pub switch_to_primary_delay_secs: u64,
    pub poll_interval_secs: u64,
    pub light_mode_accelerator: String,
    pub saved_primary_accelerator: Option<String>,
    pub gpu_index: u32,
    pub debug_logging: bool,
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            primary_model_id: String::new(),
            light_model_id: String::new(),
            threshold_mode: ThresholdMode::UsedPercent,
            high_threshold: 75.0,
            low_threshold: 55.0,
            auto_switch_back: true,
            exclude_handy_vram: true,
            switch_to_light_delay_secs: 5,
            switch_to_primary_delay_secs: 10,
            poll_interval_secs: 2,
            light_mode_accelerator: "keep".to_string(),
            saved_primary_accelerator: None,
            gpu_index: 0,
            debug_logging: false,
        }
    }
}

impl PluginConfig {
    pub fn default_path() -> Option<PathBuf> {
        std::env::var_os("APPDATA").map(|appdata| {
            PathBuf::from(appdata)
                .join("com.pais.handy")
                .join("vram_guard_plugin.json")
        })
    }

    pub fn clamp(&mut self) {
        self.switch_to_light_delay_secs = self.switch_to_light_delay_secs.clamp(1, 120);
        self.switch_to_primary_delay_secs = self.switch_to_primary_delay_secs.clamp(1, 300);
        self.poll_interval_secs = self.poll_interval_secs.clamp(1, 30);

        match self.threshold_mode {
            ThresholdMode::UsedPercent => {
                if !self.high_threshold.is_finite() {
                    self.high_threshold = 75.0;
                }
                if !self.low_threshold.is_finite() {
                    self.low_threshold = 55.0;
                }
                self.high_threshold = self.high_threshold.clamp(5.0, 100.0);
                self.low_threshold = self.low_threshold.clamp(1.0, (self.high_threshold - 1.0).max(1.0));
            }
            ThresholdMode::UsedMb => {
                if !self.high_threshold.is_finite() || self.high_threshold < 1.0 {
                    self.high_threshold = 6000.0;
                }
                if !self.low_threshold.is_finite() || self.low_threshold < 0.0 {
                    self.low_threshold = 4500.0;
                }
                if self.low_threshold >= self.high_threshold {
                    self.low_threshold = (self.high_threshold - 100.0).max(0.0);
                }
            }
            ThresholdMode::FreeMb => {
                if !self.high_threshold.is_finite() || self.high_threshold < 0.0 {
                    self.high_threshold = 2048.0;
                }
                if !self.low_threshold.is_finite() || self.low_threshold <= self.high_threshold {
                    self.low_threshold = self.high_threshold + 1024.0;
                }
            }
        }

        if !matches!(
            self.light_mode_accelerator.as_str(),
            "keep" | "cpu" | "auto" | "gpu"
        ) {
            self.light_mode_accelerator = "keep".to_string();
        }
    }

    pub fn load_from(path: &Path) -> Self {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(mut cfg) = serde_json::from_str::<Self>(&raw) {
                cfg.clamp();
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save_to(&mut self, path: &Path) -> std::io::Result<()> {
        self.clamp();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        fs::write(&tmp, json)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct SwitchDecision {
    pub action: SwitchAction,
    pub status_text: String,
    pub pending_secs: Option<u64>,
}

pub struct SwitchStateMachine {
    pub current_mode: GuardMode,
    pub pending_target: Option<GuardMode>,
    pub pending_since: Option<Instant>,
    pub is_paused: bool,
}

impl SwitchStateMachine {
    pub fn new() -> Self {
        Self {
            current_mode: GuardMode::Primary,
            pending_target: None,
            pending_since: None,
            is_paused: false,
        }
    }

    pub fn sync_external_model(&mut self, active_model_id: &str, cfg: &PluginConfig) {
        if !active_model_id.is_empty()
            && !cfg.light_model_id.is_empty()
            && active_model_id.eq_ignore_ascii_case(&cfg.light_model_id)
            && !cfg.primary_model_id.eq_ignore_ascii_case(&cfg.light_model_id)
        {
            self.current_mode = GuardMode::Light;
        } else {
            self.current_mode = GuardMode::Primary;
        }
        self.reset_pending();
    }

    pub fn notify_switch_completed(&mut self, new_mode: GuardMode) {
        self.current_mode = new_mode;
        self.reset_pending();
    }

    pub fn reset_pending(&mut self) {
        self.pending_target = None;
        self.pending_since = None;
    }

    pub fn evaluate(&mut self, snap: &VramSnapshot, cfg: &PluginConfig, now: Instant) -> SwitchDecision {
        if !cfg.enabled {
            self.reset_pending();
            return SwitchDecision {
                action: SwitchAction::None,
                status_text: "Disabled".to_string(),
                pending_secs: None,
            };
        }

        if self.is_paused {
            self.reset_pending();
            return SwitchDecision {
                action: SwitchAction::None,
                status_text: "Paused".to_string(),
                pending_secs: None,
            };
        }

        if snap.total_mb <= 0.0
            || !snap.effective_used_mb.is_finite()
            || !snap.effective_free_mb.is_finite()
        {
            self.reset_pending();
            return SwitchDecision {
                action: SwitchAction::None,
                status_text: "Detecting GPU...".to_string(),
                pending_secs: None,
            };
        }

        if cfg.primary_model_id.is_empty()
            || cfg.light_model_id.is_empty()
            || cfg.primary_model_id.eq_ignore_ascii_case(&cfg.light_model_id)
        {
            self.reset_pending();
            return SwitchDecision {
                action: SwitchAction::None,
                status_text: "Select Models".to_string(),
                pending_secs: None,
            };
        }

        match self.current_mode {
            GuardMode::Primary => {
                if Self::is_high(snap, cfg) {
                    self.advance_pending(
                        GuardMode::Light,
                        SwitchAction::SwitchToLight,
                        cfg.switch_to_light_delay_secs,
                        "Switching in",
                        now,
                    )
                } else {
                    self.reset_pending();
                    SwitchDecision {
                        action: SwitchAction::None,
                        status_text: "Primary Active".to_string(),
                        pending_secs: None,
                    }
                }
            }
            GuardMode::Light => {
                if !cfg.auto_switch_back {
                    self.reset_pending();
                    return SwitchDecision {
                        action: SwitchAction::None,
                        status_text: "Light Active (Manual Restore)".to_string(),
                        pending_secs: None,
                    };
                }

                if Self::is_low(snap, cfg) {
                    self.advance_pending(
                        GuardMode::Primary,
                        SwitchAction::SwitchToPrimary,
                        cfg.switch_to_primary_delay_secs,
                        "Restoring in",
                        now,
                    )
                } else {
                    self.reset_pending();
                    SwitchDecision {
                        action: SwitchAction::None,
                        status_text: "Light Active".to_string(),
                        pending_secs: None,
                    }
                }
            }
        }
    }

    fn advance_pending(
        &mut self,
        target: GuardMode,
        action_ready: SwitchAction,
        delay_secs: u64,
        prefix: &str,
        now: Instant,
    ) -> SwitchDecision {
        if self.pending_target != Some(target) || self.pending_since.is_none() {
            self.pending_target = Some(target);
            self.pending_since = Some(now);
        }

        let elapsed = now
            .checked_duration_since(self.pending_since.unwrap())
            .unwrap_or(Duration::ZERO);
        let req = Duration::from_secs(delay_secs);
        if elapsed >= req {
            SwitchDecision {
                action: action_ready,
                status_text: format!("{prefix} 0s"),
                pending_secs: Some(0),
            }
        } else {
            let rem = (req - elapsed).as_secs_f64().ceil() as u64;
            SwitchDecision {
                action: SwitchAction::None,
                status_text: format!("{prefix} {rem}s…"),
                pending_secs: Some(rem),
            }
        }
    }

    pub fn is_high(snap: &VramSnapshot, cfg: &PluginConfig) -> bool {
        match cfg.threshold_mode {
            ThresholdMode::UsedPercent => snap.effective_used_pct >= cfg.high_threshold,
            ThresholdMode::UsedMb => snap.effective_used_mb >= cfg.high_threshold,
            ThresholdMode::FreeMb => snap.effective_free_mb <= cfg.high_threshold,
        }
    }

    pub fn is_low(snap: &VramSnapshot, cfg: &PluginConfig) -> bool {
        match cfg.threshold_mode {
            ThresholdMode::UsedPercent => snap.effective_used_pct <= cfg.low_threshold,
            ThresholdMode::UsedMb => snap.effective_used_mb <= cfg.low_threshold,
            ThresholdMode::FreeMb => snap.effective_free_mb >= cfg.low_threshold,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_cfg(mode: ThresholdMode, high: f64, low: f64) -> PluginConfig {
        PluginConfig {
            enabled: true,
            primary_model_id: "parakeet-ultra".into(),
            light_model_id: "canary-180m".into(),
            threshold_mode: mode,
            high_threshold: high,
            low_threshold: low,
            auto_switch_back: true,
            exclude_handy_vram: true,
            switch_to_light_delay_secs: 5,
            switch_to_primary_delay_secs: 10,
            poll_interval_secs: 2,
            ..Default::default()
        }
    }

    fn mk_snap(total: f64, used: f64, handy: f64, exclude: bool) -> VramSnapshot {
        let eff_used = if exclude { (used - handy).max(0.0) } else { used };
        let eff_free = (total - eff_used).max(0.0);
        let pct = if total > 0.0 { (eff_used / total) * 100.0 } else { 0.0 };
        VramSnapshot {
            gpu_name: "TestGPU".into(),
            provider: "Test".into(),
            total_mb: total,
            used_mb: used,
            free_mb: total - used,
            handy_used_mb: handy,
            effective_used_mb: eff_used,
            effective_free_mb: eff_free,
            effective_used_pct: pct,
        }
    }

    #[test]
    fn used_percent_sustain_and_deadband() {
        let cfg = mk_cfg(ThresholdMode::UsedPercent, 75.0, 55.0);
        let mut sm = SwitchStateMachine::new();
        let t0 = Instant::now();

        assert_eq!(sm.evaluate(&mk_snap(8000.0, 4000.0, 0.0, true), &cfg, t0).action, SwitchAction::None);
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 6400.0, 0.0, true), &cfg, t0 + Duration::from_secs(1)).action, SwitchAction::None);
        // Spike drops
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 4000.0, 0.0, true), &cfg, t0 + Duration::from_secs(3)).action, SwitchAction::None);
        // Sustained high
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 6400.0, 0.0, true), &cfg, t0 + Duration::from_secs(4)).action, SwitchAction::None);
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 6400.0, 0.0, true), &cfg, t0 + Duration::from_secs(8)).action, SwitchAction::None);
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 6400.0, 0.0, true), &cfg, t0 + Duration::from_secs(9)).action, SwitchAction::SwitchToLight);

        sm.notify_switch_completed(GuardMode::Light);
        // Deadband 65%
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 5200.0, 0.0, true), &cfg, t0 + Duration::from_secs(30)).action, SwitchAction::None);
        // Drops <= 55%, wait 10s
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 3200.0, 0.0, true), &cfg, t0 + Duration::from_secs(31)).action, SwitchAction::None);
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 3200.0, 0.0, true), &cfg, t0 + Duration::from_secs(40)).action, SwitchAction::None);
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 3200.0, 0.0, true), &cfg, t0 + Duration::from_secs(41)).action, SwitchAction::SwitchToPrimary);
    }

    #[test]
    fn auto_switch_back_off_stays_light() {
        let mut cfg = mk_cfg(ThresholdMode::UsedPercent, 75.0, 55.0);
        cfg.auto_switch_back = false;
        let mut sm = SwitchStateMachine::new();
        let t0 = Instant::now();

        sm.notify_switch_completed(GuardMode::Light);
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 800.0, 0.0, true), &cfg, t0).action, SwitchAction::None);
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 800.0, 0.0, true), &cfg, t0 + Duration::from_secs(300)).action, SwitchAction::None);
    }

    #[test]
    fn free_mb_and_used_mb_and_exclude_handy() {
        let cfg_free = mk_cfg(ThresholdMode::FreeMb, 2000.0, 3500.0);
        let mut sm = SwitchStateMachine::new();
        let t0 = Instant::now();
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 6200.0, 0.0, true), &cfg_free, t0).action, SwitchAction::None);
        assert_eq!(sm.evaluate(&mk_snap(8000.0, 6200.0, 0.0, true), &cfg_free, t0 + Duration::from_secs(5)).action, SwitchAction::SwitchToLight);

        let cfg_used = mk_cfg(ThresholdMode::UsedMb, 6000.0, 4500.0);
        let mut sm2 = SwitchStateMachine::new();
        assert_eq!(sm2.evaluate(&mk_snap(8000.0, 6700.0, 700.0, true), &cfg_used, t0).action, SwitchAction::None);
        assert_eq!(sm2.evaluate(&mk_snap(8000.0, 6700.0, 700.0, true), &cfg_used, t0 + Duration::from_secs(5)).action, SwitchAction::SwitchToLight);
        sm2.notify_switch_completed(GuardMode::Light);
        // Handy frees 700MB, effective still 6000MB > 4500MB low -> no flap
        assert_eq!(sm2.evaluate(&mk_snap(8000.0, 6000.0, 0.0, true), &cfg_used, t0 + Duration::from_secs(30)).action, SwitchAction::None);
    }

    #[test]
    fn debug_logging_defaults_off_for_legacy_configs() {
        let cfg: PluginConfig = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert!(!cfg.debug_logging);
    }
}
