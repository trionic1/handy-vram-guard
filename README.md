# Handy VRAM Guard

An in-app Windows plugin for **[Handy](https://github.com/cjpais/Handy)** that automatically switches to a smaller speech-to-text model when a heavy game uses your GPU memory, then switches back when you're done.

![VRAM Guard overview inside Handy](assets/screenshot-overview.png)

## What It Does & Why

Large speech models (like Parakeet Ultra) are accurate, but they take up GPU memory (VRAM) and compete with demanding 3D games. Meanwhile, light 2D games (like Minecraft or Terraria) leave plenty of VRAM free, so downgrading there isn't necessary.

**Handy VRAM Guard** lives directly inside Handy's own **Settings** sidebar (`VRAM Guard`) and solves this automatically:

- **Watches your GPU memory:** Uses your GPU's real VRAM usage (NVIDIA via NVML, or AMD/Intel via Windows DXGI + Performance Counters) and subtracts Handy's own VRAM so Handy never trips over its own footprint.
- **Switches when needed, not on light games:** Only switches to your **Light Model** after VRAM stays above your trigger threshold for a few seconds (ignoring brief spikes and light 2D games).
- **Switches back when you close the game:** With **Automatically switch back to Normal model when VRAM frees up** checked, Handy returns to your high-accuracy **Normal Model** as soon as VRAM drops back down.
- **Zero restarts & zero UI VRAM:** Runs inside Handy using its own live model-switching API, so Handy never closes, never loses its tray icon, and never interrupts an active recording.

![VRAM Guard switching rules inside Handy](assets/screenshot-rules.png)

## Features

- **Native Handy Settings tab:** Configure everything inside Handy — no config files to edit by hand.
- **Separate Normal & Light models:** Pick from all models you already have downloaded in Handy.
- **Optional CPU fallback:** Force the Light model onto `CPU` (0 MB VRAM) during heavy games, and restore your original GPU/Auto setting when you exit.
- **Flexible thresholds:** Measure VRAM by **Used (%)**, **Free (MB)**, or **Used (MB)** with custom wait delays to prevent flickering.
- **Pause & manual controls:** Pause auto-switching or switch models on demand from the UI.
- **Opt-in debug log:** Off by default; enable **Show debug log** anytime if you want to inspect live diagnostics.

## Installation (Windows)

No Rust toolchain or source code clone is needed if you use the release build:

1. Download **`handy-vram-guard-v1.0.0-win-x64.zip`** from the [Latest Release](https://github.com/trionic1/handy-vram-guard/releases/latest) and extract it.
2. Right-click **`install.ps1`** → **Run with PowerShell** (or run `.\install.ps1` in PowerShell).
   - *Manual install:* Copy `wtsapi32.dll` directly into your Handy install folder (usually `%LOCALAPPDATA%\Handy\`) and restart Handy.
3. Open Handy and click **VRAM Guard** in the left sidebar.

## Uninstall

Run **`uninstall.ps1`** in PowerShell (or delete `wtsapi32.dll` from `%LOCALAPPDATA%\Handy\` and restart Handy).

## Build From Source

Requires [Rust](https://rustup.rs/) (`x86_64-pc-windows-msvc`):

```powershell
git clone https://github.com/trionic1/handy-vram-guard.git
cd handy-vram-guard
cargo test
.\install.ps1
```

## Compatibility

- **OS:** Windows 10 / Windows 11 (x64)
- **GPU:** NVIDIA (NVML), AMD, and Intel (DXGI + Windows PDH)
- **Handy:** Tested on Handy `v0.10.2`

## License

[MIT](LICENSE)
