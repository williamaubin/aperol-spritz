# 🍊 Aperol Spritz MultiGPU

> **Made in Brazil 🇧🇷** — A custom Multi-GPU fork of **VODKA**, built to offload Frame Generation and final display presentation onto a secondary GPU via a one-way asynchronous DX12 pipeline.

---

## 🚀 How It Works

Instead of making your primary GPU render the 3D scene, upscale it, *and* generate extra frames (which saturates VRAM and GPU compute), **Aperol Spritz MultiGPU** splits the workload across two graphics cards:

* **Primary GPU (GPU 1):** Handles 3D rendering and a single clean upscaling pass (DLSS, FSR, or XeSS) with zero frame-gen VRAM overhead.
* **Secondary GPU (GPU 2 — connected to your monitor):** Receives the rendered frame, depth buffer, and motion vectors over PCIe via a 3-frame async ring buffer (`vodka_mgpu_offload.dll`), runs **AMD FSR 3.1.6 2× Frame Generation**, composites the HUD/overlay, and presents directly to your display — with **no round-trip back to GPU 1** and **no double upscaling**.

---

## 📋 Requirements

1. **Two DirectX 12 GPUs** installed in your PC (for example, an RTX 3050 as Primary GPU and an RTX A400 / secondary GPU dedicated to Frame Gen & display).
2. **Monitor plugged physically into the Secondary GPU (GPU 2).**
3. **Runtimes downloaded inside the launcher:** Open the **Runtimes** tab in `Aperol Spritz.exe` and install **FSR** (plus DLSS/XeSS if used on GPU 1) before launching.

---

## ⚙️ Recommended Setup (`Settings → Upscaling`)

* **Upscaling (Primary GPU · GPU 1):** `DLSS` / `FSR` / `XeSS` (`Quality` or `Balanced` recommended)
* **Frame Generation:** `2×`
* **Multi-GPU Offload:** `FSR 3.1.6 2× Frame Gen + Display (GPU 2)` *(Intel XeSS 2× FG offload is currently experimental)*
* **Secondary GPU (GPU 2):** Select the GPU connected to your monitor.

Press **`F9`** in-game to monitor real-time base FPS, total generated FPS `(XX)`, secondary GPU usage, and `+XX fg` frame generation rate.

---

## 🙏 Credits & License

* Forked from the original **VODKA** project by **skuza** and upstream contributors.
* Licensed under **GPL-3.0** — full source code included in this repository.
* Developed and tested in Brazil 🇧🇷.
* Forked from the original **VODKA** project by **skuza** and upstream contributors.
* Licensed under **GPL-3.0** — full source code included in this repository.
* Developed and tested in Brazil 🇧🇷.
