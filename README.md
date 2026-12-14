<p align="center">
  <img src="launcher/src/assets/aperol-logo.png" alt="Aperol Spritz MultiGPU" width="240" />
</p>

<h1 align="center">Aperol Spritz MultiGPU</h1>

<p align="center">
  <strong>Dual-GPU Offload Fork of <a href="https://github.com/skuza-oss/vodka">VODKA</a></strong><br/>
  Render on <strong>GPU 1</strong> · Upscale, Generate Frames, Frame Warp &amp; Present on <strong>GPU 2</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Release-v4.2.1-FF6B1A?style=for-the-badge" alt="Release v4.2.1" />
  <img src="https://img.shields.io/badge/Upstream_Base-VODKA_v0.7.0-222226?style=for-the-badge" alt="VODKA v0.7.0 Base" />
  <img src="https://img.shields.io/badge/API-Direct3D_12_Multi--GPU-0078D4?style=for-the-badge" alt="Direct3D 12 Multi-GPU" />
  <img src="https://img.shields.io/badge/OS-Windows_10%2F11_x64-0078D4?style=for-the-badge" alt="Windows x64" />
</p>

---

## Overview

**Aperol Spritz MultiGPU** is a high-performance dual-GPU fork of [VODKA](https://github.com/skuza-oss/vodka) (Windows D3D12 compatibility layer and desktop launcher). It splits the rendering pipeline cleanly across two GPUs using a **one-way asynchronous cross-adapter DMA pipeline**:

- **GPU 1 (Render GPU)** renders the 3D scene and immediately starts Frame `N+1` without waiting for upscaling, frame generation, late reprojection, or display presentation.
- **GPU 2 (Secondary / Display GPU)** receives the rendered frame, depth buffer, motion vectors, and camera metadata over PCIe via a dedicated DMA Copy Queue, runs **Temporal Super Resolution (`Intel XeSS 2.0` or `AMD FSR 3.1.6`) + `2× Frame Generation` + `FSR 1 RCAS` Sharpening + `GPU 2 Async Frame Warp`**, and presents directly to the monitor plugged into GPU 2.

This lets mid-range or VRAM-constrained primary GPUs (such as an **RTX 3050 6 GB**) offload post-processing, temporal upscaling, frame generation, low-latency camera reprojection, and swapchain overhead onto a compact secondary GPU (such as an **NVIDIA RTX A400 4 GB**, GTX, Intel Arc, or Radeon card).

---

## What's New in v4.2.1 (Latest Release)

### Phase 2 — GPU 2 Async Frame Warp & Pro Telemetry (`v4.2` → `v4.2.1`)
- **GPU 2 Async Frame Warp (`FW 2` — Low-Latency Reprojection on GPU 2):**
  - Dedicated D3D12 compute shader (`cs_frame_warp` / `cs_5_1`) running **100% on GPU 2** (`~0.5 ms` on RTX A400, **0% cost on GPU 1**) right before Monitor Present.
  - Uses **depth-aware background-dilated gather**, parallax guard, and an **anti-ringed 5-tap Catmull-Rom** bicubic filter driven by VODKA v0.7.0's online-calibrated mouse/stick camera tracker.
  - Cuts perceived camera latency by **~40+ ms** (verified at **`-42.6 ms` in `0.51 ms`** on GPU 2) without needing `nvngx_latewarp.dll` — works on **any secondary GPU** (NVIDIA, AMD, or Intel).
  - Warps the 3D scene **before** UI/HUD compositing and XeSS-FG tagging, keeping subtitles, minimap, HUD, and F9/F10 overlays **100% locked and razor-sharp** with zero ghosting.
  - Controlled via the new launcher toggle **GPU 2 Async Frame Warp (Low Latency)** (`LARP_MGPU_FRAME_WARP=1`).
- **Upgraded F9 Pro HUD + Native TrueType Anti-Aliased Typography:**
  - Native Windows GDI TrueType font renderer (`Cascadia Mono` → `Consolas` → `Lucida Console` → `Courier New` via `GetGlyphOutlineW` with 8-bit anti-aliasing & glyph cache; override or revert via `LARP_OVERLAY_FONT=bitmap`).
  - Clean 4-block **F9 Pro HUD** layout (32 columns):
    1. **Frame Pacing (GPU 1):** FPS base + `(FG)`, `Render` resolution, framed frametime bar graph, `1% low`, `0.1% low`, `longest`.
    2. **GPU 2 - OFFLOAD:** dynamic color-coded `GPU 2` row, **live GPU 2 workload bar graph** (green `< 75%`, amber `75–89%`, red `≥ 90%`), `SR 2`, **`FW 2`** sky-cyan telemetry (`Async -42.6ms  0.51ms`), `PCIe 2`, and **`VRAM 2`** + meter bar.
    3. **SYSTEM:** `GPU 1`, compact `CPU` (`own% PC pc% t max%` — fixed Windows x64 `UniqueProcessId` offset `0x50`), `RAM | pso`.
    4. **GPU 1 VRAM:** `VRAM 1` + stacked pool breakdown.
  - Compact (`Simple`) F9 mode now also includes `GPU 1`, `GPU 2`, the **live GPU 2 workload graph**, and `FW 2`.
- **Smooth Shader Compilation Progress Bar (`v4.2.1`):**
  - Replaces the raw `made / total` top banner with a sleek Ember-themed **6 px progress bar** and smooth monotonic **1-decimal percentage** (`Compiling shaders...  10.3% → 10.7%`) with anti-freeze easing and animated activity dots, turning emerald (`Shaders ready · 100.0%`) on completion.

### Core Multi-GPU Pipeline (`v4.1` → `v4.1.1`)
- **GPU 1 Upscaler Bypass (1:1 Native Pass-through `< 0.1 ms`):** HDR-sanitized compute blit (`BYPASS_BLIT_HLSL`) + real **Halton(2, 3)** camera jitter forwarding to GPU 2 `XeSS 2.0` / `FSR 3.1.6`, with automatic pause in scaled presets (`Quality`, `Balanced`, `Performance`).
- **Dedicated GPU 1 DMA Copy Queue (`D3D12_COMMAND_LIST_TYPE_COPY`):** 3-slot VRAM→VRAM staging ring overlapping PCIe transfers asynchronously with Frame `N+1`.
- **High-Precision GPU 2 Frame Pacer & MMCSS Priority:** Windows `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION` + 250 µs micro-spin + MMCSS Games thread scheduling.
- **Full Sync with Upstream VODKA `v0.7.0`:** Warm Pipeline Manifest, sparse alias-pool, direct VRAM writes, GPU compute BC detiling, FIFO async submission, DXIL blob shedding, Radeon support, background saves, and launcher localization.

---

## Multi-GPU Feature Summary

| Feature | Description |
|---|---|
| **6 GPU 2 Offload Modes** | `XeSS 2.0 Upscaling`, `XeSS 2× Frame Gen`, `XeSS 2.0 Up + 2× FG`, `FSR 3.1.6 Upscaling`, `FSR 3.1.6 2× Frame Gen`, `FSR 3.1.6 Up + 2× FG` |
| **GPU 2 Async Frame Warp** | Depth-aware 5-tap Catmull-Rom late reprojection running 100% on GPU 2 (`~0.5 ms`, 0% GPU 1 cost, unwarped HUD/subtitles) |
| **Independent Output Resolution** | Upscale GPU 1's scene directly on GPU 2 to `Same`, `720p`, `900p`, `1080p`, `1440p`, or `4K` |
| **GPU 2 Sharpening (FSR 1 RCAS)** | Zero-cost HDR-safe Contrast Adaptive Sharpening (`0%–100%`) executed exclusively on GPU 2 |
| **VRAM Compaction Policies** | Tunable `Default`, `Aggressive`, and `Ultra` placed-buffer / sparse geometry chunk policies (`1 MiB` sparse chunks, idle unmap) for 6 GB GPUs |
| **F9 Pro HUD (TrueType)** | `Cascadia Mono` anti-aliased 4-block telemetry with live GPU 2 workload bar graph, `FW 2`, `SR 2`, `PCIe 2`, and `VRAM 2` meter |
| **Clean Upstream Sync Workflow** | Automated `scripts/sync-upstream.ps1` and `scripts/init-aperol-fork.ps1` to inspect, diff, and rebase/merge upstream VODKA updates |

---

## Real-World Benchmark (`v4.2` / `v4.2.1`)

Tested on **GPU 1: NVIDIA GeForce RTX 3050 (6 GB)** + **GPU 2: NVIDIA RTX A400 (4 GB)**, presenting to `1920×1080` with **GPU 2 Async Frame Warp ON**:

| Profile | GPU 1 Render | GPU 2 Pipeline | FPS Base → Output (2× FG) | GPU 2 Frame Warp (`FW 2`) | PCIe 2 | GPU 1 VRAM | GPU 2 Load / VRAM |
|---|---|---|---|---|---|---|---|
| **Max Sharpness (Bypass 1:1)** | `1280×720 Native` (Bypass ON + Halton Jitter) | `XeSS 2.0 Up + 2× FG → 1080p` (`BP 80%`) | `19–27 → 38–54 fps` | **`-41.9 ms` in `0.52 ms`** | `14.1 MB/f` | `4.5 / 5.1 GB` | `31%` (`0.5 / 3.3 GB`) |
| **Best FPS / Smoothness (Auto-Paused)** | `736×416 → 1280×720` (`DLSS Balanced`) | `XeSS 2.0 Up + 2× FG → 1080p` (`RCAS 80%`) | **`24–30 → 48–60 fps`** (`0 over 50 ms`) | **`-42.6 ms` in `0.51 ms`** | **`9.5 MB/f`** | `4.6 / 5.1 GB` | `39%` (`0.5 / 3.3 GB`) |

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
| `LARP_MGPU_FRAME_WARP` | `0` (Launcher toggle) | `1` enables GPU 2 Async Frame Warp (low-latency depth-aware reprojection) |
| `LARP_OVERLAY_FONT` | auto (`Cascadia Mono`) | Set a Windows TrueType monospace font name (e.g. `Consolas`), or `bitmap` for classic pixel font |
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
- [x] **Phase 2 (`v4.2` / `v4.2.1`):** **GPU 2 Async Frame Warp** (depth-aware 5-tap Catmull-Rom reprojection on GPU 2), **TrueType F9 Pro HUD** with live GPU 2 workload graph & `VRAM 2` meter, and **Smooth Decimal Shader Compilation Progress Bar**
- [ ] **Phase 3 (`v4.3` / `v5.0`):** **Streamline / DLSS-G on GPU 2** — native DLSS Frame Generation on secondary NVIDIA GPUs (including `sm_86` bridge exploration)

---

## Credits

- Upstream project: **[VODKA](https://github.com/skuza-oss/vodka)** by **skuza-oss** and contributors.
- Multi-GPU Offload architecture, branding & maintenance: **Aperol Spritz MultiGPU** (`williamaubin/aperol-spritz`).
