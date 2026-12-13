<p align="center">
  <img src="launcher/src/assets/aperol-logo.png" alt="Aperol Spritz MultiGPU" width="240" />
</p>

<h1 align="center">Aperol Spritz MultiGPU</h1>

<p align="center">
  <strong>Dual-GPU Offload Fork of <a href="https://github.com/skuza-oss/vodka">VODKA</a></strong><br/>
  Render on <strong>GPU 1</strong> · Upscale, Generate Frames &amp; Present on <strong>GPU 2</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Release-v4.1.1-FF6B1A?style=for-the-badge" alt="Release v4.1.1" />
  <img src="https://img.shields.io/badge/Upstream_Base-VODKA_v0.7.0-222226?style=for-the-badge" alt="VODKA v0.7.0 Base" />
  <img src="https://img.shields.io/badge/API-Direct3D_12_Multi--GPU-0078D4?style=for-the-badge" alt="Direct3D 12 Multi-GPU" />
  <img src="https://img.shields.io/badge/OS-Windows_10%2F11_x64-0078D4?style=for-the-badge" alt="Windows x64" />
</p>

---

## Overview

**Aperol Spritz MultiGPU** is a high-performance dual-GPU fork of [VODKA](https://github.com/skuza-oss/vodka) (Windows D3D12 compatibility layer and desktop launcher). It splits the rendering pipeline cleanly across two GPUs using a **one-way asynchronous cross-adapter DMA pipeline**:

- **GPU 1 (Render GPU)** renders the 3D scene and immediately starts Frame `N+1` without waiting for upscaling, frame generation, or display presentation.
- **GPU 2 (Secondary / Display GPU)** receives the rendered frame, depth buffer, motion vectors, and camera jitter over PCIe via a dedicated DMA Copy Queue, runs **Temporal Super Resolution (`Intel XeSS 2.0` or `AMD FSR 3.1.6`) + `2× Frame Generation` + `FSR 1 RCAS` Sharpening**, and presents directly to the monitor plugged into GPU 2.

This lets mid-range or VRAM-constrained primary GPUs (such as an **RTX 3050 6 GB**) offload post-processing, temporal upscaling, frame generation, and swapchain overhead onto a compact secondary GPU (such as an **NVIDIA RTX A400 4 GB**, GTX, Intel Arc, or Radeon card).

---

## What's New in v4.1.1 (Latest Release)

### Core Multi-GPU Patches (`v4.1` → `v4.1.1`)
- **GPU 1 Upscaler Bypass (1:1 Native Pass-through `< 0.1 ms`):**
  - New launcher toggle (`LARP_MGPU_BYPASS_UPSCALER=1`) that skips DLSS/FSR/XeSS neural passes on GPU 1 when rendering in **1:1 Native** mode (`render == output`), saving **~3.3 ms/frame** and **~150–300 MB VRAM** on GPU 1.
  - Uses a lightweight HDR-sanitized compute blit (`BYPASS_BLIT_HLSL`) that scrubs `NaN`/`Inf` values (`clamp(rgb, 0.0, 65000.0)`) and emits an explicit UAV barrier before downstream passes — eliminating black squares and reflection glitches.
- **Real Halton Camera Jitter Forwarding to GPU 2 (`XeSS 2.0` & `FSR 3.1.6`):**
  - When Bypass 1:1 is active with a temporal SR mode on GPU 2, GPU 1 generates a real **Halton(2, 3)** jitter sequence scaled to GPU 2's target output resolution and forwards exact per-frame `(jitter_x, jitter_y)` + `vectors_jittered` metadata (`SrFrameMeta`) to GPU 2.
  - GPU 2 performs **true single-pass Temporal Anti-Aliasing + Super Resolution** with zero double upscaling and zero neural cost on GPU 1.
- **Smart Scaled-Mode Auto-Pause (`render != output`):**
  - Automatically pauses GPU 1 Bypass whenever a scaled preset (`Quality`, `Balanced`, `Performance`) is selected, keeping GPU 1's upscaler active to preserve razor-sharp detail while keeping the DMA Copy Queue and High-Res Pacer fully enabled.
  - The F9 overlay `BP` badge dynamically reflects live bypass state (`bypass_live()`).
- **Dedicated GPU 1 DMA Copy Queue (`D3D12_COMMAND_LIST_TYPE_COPY`):**
  - New `PrimaryDmaCopier` uses a 3-slot VRAM→VRAM staging ring (~15 µs on GPU 1's 3D queue) and hands the `10–14 MB/frame` cross-adapter PCIe transfer to a dedicated high-priority `COPY` queue so GPU 1's 3D engine overlaps Frame `N+1` immediately.
- **High-Precision GPU 2 Frame Pacer & MMCSS Priority:**
  - Upgraded the Frame Generation pacer from coarse `Condvar::wait_timeout` to Windows **`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`** + 250 µs final micro-spin (`< 0.1 ms` pacing jitter).
  - Registered the async GPU 2 worker (`mgpu-present-worker`) with **Windows MMCSS Games priority**, keeping `Present()` timing rock-solid (`0 over 50 ms`).
- **New Aperol Spritz Visual Identity & Fork Protection:**
  - Custom transparent **Aperol Spritz MultiGPU** sidebar logo (`aperol-logo.png`), dark-obsidian **`AS` citrus badge** app icon (`icon.ico` multi-res `16–256px` + Tauri PNGs), updated `Aperol Spritz.exe` window/product branding, and upstream auto-update guard (`v4.1.1 · MultiGPU Build`).
- **Full Sync with Upstream VODKA `v0.7.0`:**
  - Incorporates all upstream v0.5.5–v0.7.0 optimizations: Warm Pipeline Manifest (`manifest_skipped`), sparse alias-pool, direct VRAM writes, GPU compute BC detiling, FIFO async submission, DXIL blob shedding, Radeon support, background saves, and launcher localization.

---

## Multi-GPU Feature Summary

| Feature | Description |
|---|---|
| **6 GPU 2 Offload Modes** | `XeSS 2.0 Upscaling`, `XeSS 2× Frame Gen`, `XeSS 2.0 Up + 2× FG`, `FSR 3.1.6 Upscaling`, `FSR 3.1.6 2× Frame Gen`, `FSR 3.1.6 Up + 2× FG` |
| **Independent Output Resolution** | Upscale GPU 1's scene directly on GPU 2 to `Same`, `720p`, `900p`, `1080p`, `1440p`, or `4K` |
| **GPU 2 Sharpening (FSR 1 RCAS)** | Zero-cost HDR-safe Contrast Adaptive Sharpening (`0%–100%`) executed exclusively on GPU 2 |
| **VRAM Compaction Policies** | Tunable `Default`, `Aggressive`, and `Ultra` placed-buffer / sparse geometry chunk policies (`1 MiB` sparse chunks, idle unmap) for 6 GB GPUs |
| **Live F9 Multi-GPU Telemetry** | Real-time `GPU 2 %`, `ms`, `+FG` counter, `SR 2` backend/resolution/`BP`/`RCAS` badge, `PCIe 2 MB/frame`, and `VRAM 2` usage |
| **Clean Upstream Sync Workflow** | Automated `scripts/sync-upstream.ps1` and `scripts/init-aperol-fork.ps1` to inspect, diff, and rebase/merge upstream VODKA updates |

---

## Real-World Benchmark (`v4.1.1`)

Tested on **GPU 1: NVIDIA GeForce RTX 3050 (6 GB)** + **GPU 2: NVIDIA RTX A400 (4 GB)**, presenting to `1920×1080`:

| Profile | GPU 1 Render | GPU 2 Pipeline | Boat Scene (`~2.8–3.0k draws`) | Open Areas (`~1.4–2.0k draws`) | PCIe 2 | GPU 1 VRAM | GPU 2 Load |
|---|---|---|---|---|---|---|---|
| **Max Sharpness (Bypass 1:1)** | `1280×720 Native` (Bypass ON + Halton Jitter) | `XeSS 2.0 Up + 2× FG → 1080p` (`BP 60%`) | `20 (40) fps` (`49.5 ms`) | `27–28 (53–56) fps` | `14.1 MB/f` | `4.4–4.5 GB` | `33%` (`16.3 ms`) |
| **Best FPS / Balance (Auto-Paused)** | `848×480 → 1280×720` (`DLSS Quality`) | `XeSS 2.0 Up + 2× FG → 1080p` (`RCAS 60%`) | **`23–24 (47) fps`** (`42.4 ms`, `0 over 50 ms`) | **`30 (60) fps` locked** | **`10.3 MB/f`** | **`4.2 GB`** (`no_room=0`) | `38%` (`16.0 ms`) |

---

## Building from Source (Windows)

### Prerequisites
- **Rust** (`rustup` with MSVC toolchain) + **Visual Studio Build Tools (C++ workload)**
- **Node.js 22+** and **pnpm** (`corepack enable` or `npm i -g pnpm`)
- **Git**

### One-Command Build
```powershell
powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1
```
Output binaries are staged in `dist-mgpu-test\`:
- `Aperol Spritz.exe` (Desktop Launcher)
- `vodka.exe` (D3D12 Compatibility Layer)
- `vodka_mgpu_offload.dll` (Cross-Adapter Multi-GPU Offload Runtime)

*(Optional: pass `-CopyRuntimesFrom "<path>"` to copy DLSS/FSR/XeSS runtime DLLs and shader replacements into `dist-mgpu-test\`.)*

---

## Useful Environment Overrides

| Variable | Default | Effect |
|---|---|---|
| `LARP_MGPU_BYPASS_UPSCALER` | `0` (Launcher toggle) | `1` enables 1:1 Native GPU 1 Upscaler Bypass |
| `LARP_MGPU_BYPASS_JITTER` | `1` (auto) | `0` disables Halton jitter forwarding to GPU 2 |
| `LARP_MGPU_BYPASS_ALLOW_SCALED` | `0` | `1` overrides scaled-mode auto-pause (bilinear fallback) |
| `LARP_MGPU_DMA_COPY` | `1` | `0` disables dedicated GPU 1 DMA Copy Queue (A/B testing) |
| `LARP_HIGH_RES_PACER` | `1` | `0` reverts GPU 2 Frame Gen pacer to legacy `Condvar` |
| `LARP_XESS_JITTER` | `default` | `negate` / `zero` overrides XeSS 2.0 jitter convention on GPU 2 |

---

## Keeping in Sync with Upstream VODKA

See [`FORK-WORKFLOW.md`](FORK-WORKFLOW.md) for the full guide. Quick commands:
```powershell
# 1. Inspect new upstream commits and generate a conflict report
powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode inspect

# 2. Merge upstream into a safe temporary sync branch
powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode sync

# 3. After testing, promote to aperol-mgpu
powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode promote
```

---

## Roadmap

- [x] **Phase 0 (`v4.0`):** Sync Multi-GPU v3.9 onto upstream **VODKA v0.7.0**
- [x] **Phase 1 (`v4.1` / `v4.1.1`):** GPU 1 Upscaler Bypass (1:1 Native + HDR sanitizer + Halton Jitter forwarding), Dedicated GPU 1 DMA Copy Queue, High-Res GPU 2 Frame Pacer + MMCSS, new Aperol Spritz branding
- [ ] **Phase 2 (`v4.2`):** **GPU 2 Frame Warp / Async Reprojection** — low-latency late camera reprojection running exclusively on GPU 2 to slash Frame Gen input lag at zero GPU 1 cost
- [ ] **Phase 3 (`v4.3` / `v5.0`):** **Streamline / DLSS-G on GPU 2** — native DLSS Frame Generation on secondary NVIDIA GPUs (including `sm_86` bridge exploration)

---

## Credits

- Upstream project: **[VODKA](https://github.com/skuza-oss/vodka)** by **skuza-oss** and contributors.
- Multi-GPU Offload architecture, branding & maintenance: **Aperol Spritz MultiGPU** (`williamaubin/aperol-spritz`).
