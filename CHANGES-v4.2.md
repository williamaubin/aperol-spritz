# Aperol Spritz MultiGPU v4.2

Base: **VODKA v0.7.0** + **Aperol Spritz MultiGPU v4.1.1**

## Principais novidades

### 1. GPU 2 Async Frame Warp (`FW 2`) — Baixa Latência 100% na GPU 2
- **Compute Shader D3D12 dedicado na GPU 2** (`cs_frame_warp` / `cs_5_1` em `vodka_mgpu_offload.dll`):
  - Reprojeção **depth-aware** com dilatação de fundo (`background-dilated gather`), guarda de paralaxe e filtro bicúbico **Catmull-Rom 5-tap anti-ringed** + proteção de borda.
  - Roda **0% na GPU 1** e apenas **~0.2–0.5 ms na GPU 2** imediatamente antes do Present no monitor.
  - Aplicado **antes** do `composite_and_present` (e antes de `tag_cb` no XeSS FG), garantindo que **HUD do jogo, legendas e overlays F9/F10 permaneçam 100% nítidos e sem ghosting**.
- **Rastreamento de câmera calibrado em tempo real** (`framewarp.rs` → `dlssfg.rs` → `mgpu_offload.rs`):
  - Reaproveita o calibrador online de mouse/analógico do VODKA v0.7.0 sem precisar da `nvngx_latewarp.dll` (funciona em **qualquer GPU 2** — NVIDIA RTX/GTX, AMD Radeon ou Intel Arc).
  - Suporta os 4 caminhos de apresentação da GPU 2: **Upscale (XeSS/FSR)**, **Frame Gen (XeSS FG / FSR FG)**, **Frame Kept** (reprojeção residual no frame real) e **XeSS Up + FG**.
  - Telemetria de hardware via timestamp D3D12 da GPU 2 (`vodka_mgpu_frame_warp_us`).

### 2. F9 Pro HUD + Fonte TrueType Anti-Aliased
- **Tipografia TrueType nativa via Windows GDI** (`overlay/font.rs` + `overlay.rs`):
  - Usa automaticamente `Cascadia Mono` → `Consolas` → `Lucida Console` → `Courier New` (`GetGlyphOutlineW` com anti-aliasing 8-bit em cache), deixando números, letras e menus **F9 / F10** muito mais limpos e legíveis.
  - Pode ser customizada ou revertida via variável de ambiente: `LARP_OVERLAY_FONT=Consolas` ou `LARP_OVERLAY_FONT=bitmap`.
- **Novo layout F9 Pro HUD em 4 blocos (32 colunas)** (`overlay/perf.rs`):
  1. **Frame Pacing (GPU 1):** FPS base + `(FPS gerado)`, tempo de quadro, resolução `Render` (`rw x rh > uw x uh`), gráfico de frametime com trilho emoldurado, `1% low`, `0.1% low` e `longest`.
  2. **GPU 2 - OFFLOAD:**
     - Linha `GPU 2` com cor dinâmica (`%`, `ms`, `+fg`).
     - **Gráfico de barras em tempo real da carga da GPU 2** (verde `< 75%`, âmbar `75–89%`, vermelho `>= 90%`).
     - `SR 2` (upscaler ativo na GPU 2), **`FW 2`** em azul ciano (`Async -X.Xms  X.XXms`), `PCIe 2` (`MB/frame`), `VRAM 2` + **barra medidora de VRAM da GPU 2**.
  3. **SYSTEM:** `GPU 1`, `CPU` compacto (`own% PC pc% t max%`), `RAM | N pso` (+ `compiling` quando houver shaders na fila).
  4. **GPU 1 VRAM:** `VRAM 1` (`used / target / budget GB`) + breakdown por pools de memória + `shared`.
- **Modo F9 Compacto (`Simple`) atualizado:** mostra FPS, `1% low`, `GPU 1`, `GPU 2`, **gráfico ao vivo da GPU 2** e status `FW 2`.

### 3. Launcher Aperol Spritz v4.2
- Novo toggle **GPU 2 Async Frame Warp (Low Latency)** em **Settings → Upscaling → Multi-GPU Offload** (`offloadFrameWarp` → `LARP_MGPU_FRAME_WARP=1`).
- Banner de resumo Multi-GPU atualizado com badge **`+ Async Frame Warp`** quando ativado.
- Badge lateral do launcher atualizado para **`v4.2`**.
- Corrigido log cosmético de inicialização `bypass_jitter` da v4.1.1 e silenciado o warning `dead_code` em `CompositePass::rtv_heap`.

---

## Arquivos incluídos em `aperol-v4.2.zip`

| Arquivo | Mudança |
|---|---|
| `crates/vodka-mgpu-offload/src/lib.rs` | Shader `cs_frame_warp`, `FrameWarpPass`, ABI `vodka_mgpu_set_frame_warp` / `vodka_mgpu_frame_warp_us`, timestamps GPU 2 e integração nos 4 caminhos de Present |
| `crates/larp-gpu/src/framewarp.rs` | Suporte `LARP_MGPU_FRAME_WARP`, `MgpuWarpStats`, `compute_mgpu_warp` e `compute_mgpu_warp_residual` (isolado do Reflex 2 da GPU 1) |
| `crates/larp-gpu/src/dlssfg.rs` | Captura de câmera/matrizes `LAST_MGPU_WARP` para a GPU 2 |
| `crates/larp-gpu/src/mgpu_offload.rs` | Carregamento dinâmico do Frame Warp na DLL, envio assíncrono em todos os jobs GPU 2, banner `v7 (Aperol v4.2)` |
| `crates/larp-gpu/src/overlay/font.rs` | Rasterizador TrueType GDI (`Cascadia Mono` / `Consolas`) com cache e fallback bitmap |
| `crates/larp-gpu/src/overlay.rs` | Blending anti-aliased TrueType, peso bold para títulos/cabeçalhos, trilho emoldurado em `Band::Bars`, cores `warn_rgb` / `danger_rgb` |
| `crates/larp-gpu/src/overlay/perf.rs` | F9 Pro HUD em 4 blocos (32 colunas), gráfico de carga GPU 2 ao vivo, barra `VRAM 2`, telemetria `FW 2` e modo compacto melhorado |
| `launcher/src-tauri/src/config.rs` | Campo `offload_frame_warp` (`offloadFrameWarp`) em `LaunchOptions` |
| `launcher/src-tauri/src/process.rs` | Envio e gerenciamento da env `LARP_MGPU_FRAME_WARP` |
| `launcher/src/types.ts` | Campo `offloadFrameWarp: boolean` |
| `launcher/src/controls.ts` | Toggle **GPU 2 Async Frame Warp (Low Latency)** na aba Multi-GPU |
| `launcher/src/main.ts` | Regras de estado, badge `+ Async Frame Warp` e versão `v4.2` |
| `CHANGES-v4.2.md` | Este documento |
