# Aperol Spritz MultiGPU v3.5 — Bloco B (Output Super Resolution na GPU 2 + Launcher)

Este pacote inclui **todo o Bloco A (v3.4)** + **todo o Bloco B (v3.5)** e atualiza o **Launcher (`Aperol Spritz.exe`)** com os seletores de resolução de saída e nitidez RCAS na GPU 2.

---

## O que mudou no Bloco B (v3.5, ABI v5)

### 1. Compute Shaders nativos **AMD FSR 1.0 EASU + RCAS** na GPU 2 ([vodka-mgpu-offload/src/lib.rs](file:///home/antigravity/workspace_src/crates/vodka-mgpu-offload/src/lib.rs))
- **ABI v5** (`ABI_VERSION = 5`) com novo export `vodka_mgpu_set_upscale(sharpen: f32)`.
- **FSR 1.0 EASU (`cs_5_1`):** upscaling espacial adaptativo a bordas (12-tap direcional Lanczos-2 via `GatherRed/Green/Blue` + clamping anti-ringing) rodando diretamente na **GPU 2 (RTX A400)**.
- **FSR 1.0 RCAS (`cs_5_1`):** nitidez adaptativa ao contraste com proteção contra ruído/dithering e suporte a SDR e HDR.
- **Compatível com todos os caminhos da GPU 2:**
  - **Intel XeSS-FG 2× (`submit_xess`):** roda EASU + RCAS antes de taguear `RES_HUDLESS_COLOR` na resolução final da janela (`out_w × out_h`), mantendo `RES_DEPTH` e `RES_MOTION_VECTOR` na resolução de renderização (zero erro `-14`).
  - **AMD FSR 3.1.6 FG 2× (`submit_fg` + `present_kept`):** roda EASU + RCAS antes do FSR-FG, aloca o frame gerado em `out_w × out_h` e reaproveita o cache `sec_kept_out` no `present_kept` (zero retrabalho).
  - **Plain present (`submit_plain`):** menus e cenas sem FG também recebem EASU + RCAS até `out_w × out_h`.
- **Zero sobrecarga quando desativado:** se `LARP_MGPU_OUTPUT_RES` for `same` e `LARP_MGPU_SHARPEN` for `auto`/`off`, nenhum compute shader é disparado.

### 2. Desacoplamento de resolução GPU 1 vs GPU 2 ([mgpu_offload.rs](file:///home/antigravity/workspace_src/crates/larp-gpu/src/mgpu_offload.rs), [host.rs](file:///home/antigravity/workspace_src/crates/larp-gpu/src/host.rs), [dlssfg.rs](file:///home/antigravity/workspace_src/crates/larp-gpu/src/dlssfg.rs), [overlay/perf.rs](file:///home/antigravity/workspace_src/crates/larp-gpu/src/overlay/perf.rs))
- A GPU 1 (RTX 3050) renderiza a cena e o plano de UI na **Game Resolution** (`LARP_RESOLUTION`, ex.: `960x540`, `1024x576` ou `1280x720`), reduzindo uso de GPU 1, VRAM (spillover `shared`) e tráfego no PCIe.
- A GPU 2 (RTX A400) cria a janela, o swap chain (XeSS-FG ou DXGI), o Frame Generation e o overlay F9/F10 na **GPU 2 Output Resolution** (`LARP_MGPU_OUTPUT_RES`, ex.: `1280x720`, `1600x900`, `1920x1080`, `2560x1440`, `3840x2160`).
- **Nova linha `SR 2` no overlay F9 completo:** exibe em tempo real o estado ativo (ex.: `FSR1 1920x1080  RCAS 40%` ou `RCAS 40%`).

### 3. Seletores no Launcher ([config.rs](file:///home/antigravity/workspace_src/launcher/src-tauri/src/config.rs), [process.rs](file:///home/antigravity/workspace_src/launcher/src-tauri/src/process.rs), [settings.rs](file:///home/antigravity/workspace_src/launcher/src-tauri/src/settings.rs), [types.ts](file:///home/antigravity/workspace_src/launcher/src/types.ts), [controls.ts](file:///home/antigravity/workspace_src/launcher/src/controls.ts), [main.ts](file:///home/antigravity/workspace_src/launcher/src/main.ts))
- **Settings → Upscaling & Frame Gen → Multi-GPU Offload:**
  - **GPU 2 Output Resolution (FSR 1 EASU):** `Same as Game Resolution`, `1280×720`, `1600×900`, `1920×1080`, `2560×1440`, `3840×2160`.
  - **GPU 2 Sharpening (FSR 1 RCAS):** `Auto (40% when upscaling)`, `Off`, `Subtle (20%)`, `Balanced (40%)`, `Crisp (60%)`, `Strong (80%)`, `Maximum (100%)`.
- **Settings → Graphics → Resolution (GPU 1):** adicionadas **`960x540`** e **`1024x576`** para aliviar VRAM e compute da RTX 3050 enquanto a RTX A400 reconstrói a imagem final em `720p` ou `1080p`.
- Variáveis `LARP_MGPU_OUTPUT_RES` e `LARP_MGPU_SHARPEN` registradas em `MANAGED_LARP_ENV_KEYS` e validadas com testes unitários (`cargo test`).

---

## Combinações recomendadas para RTX 3050 6 GB + RTX A400

| Objetivo | Game Resolution (GPU 1) | GPU 2 Output Resolution | GPU 2 RCAS | Efeito esperado |
| --- | --- | --- | --- | --- |
| **Mais FPS + menos VRAM na 3050** | `960x540` ou `1024x576` | `1280x720` | `Auto (40%)` ou `60%` | Alivia GPU 1 + spillover `shared` para cravar **30 → 60 fps** |
| **Full HD grátis na A400** | `1280x720` | `1920x1080` | `Auto (40%)` | Mesmo peso na 3050; imagem final **1080p** com EASU+RCAS+XeSS-FG na A400 |
| **Equilíbrio 1080p leve** | `1024x576` | `1920x1080` | `Balanced (40%)` | Menos carga/VRAM na 3050 e tela cheia **1080p** na A400 |
