# Aperol Spritz MultiGPU — v3.6 (XeSS 2.0 & FSR 3.1.6 Upscaling + Frame Gen na GPU 2)

## Novidades da v3.6

### 1. Seletor simétrico de modos Multi-GPU (XeSS 2.0 e FSR 3.1.6 na GPU 2)
O dropdown **Multi-GPU Offload** no launcher agora oferece todas as 7 combinações simétricas:
- **Off (Single GPU)** (`off`)
- **Intel XeSS 2.0 Upscaling (GPU 2)** (`xess_up`) — Upscaling temporal/neural XeSS 2.0 direto na GPU 2 (sem Frame Gen; funciona em 1:1 como XeSS Native AA ou escalando ex. `1280×720 → 1920×1080`)
- **Intel XeSS 2× Frame Gen (GPU 2)** (`xessfg`) — XeSS-FG 2× + FSR 1.0 EASU/RCAS opcional na GPU 2
- **Intel XeSS 2.0 Upscaling + 2× Frame Gen (GPU 2)** (`xess_up_fg`) — Pipeline completo **XeSS 2.0 SR → RCAS → XeSS-FG 2×** na GPU 2
- **AMD FSR 3.1.6 Upscaling (GPU 2)** (`fsr_up`) — Upscaling temporal FSR 3.1.6 direto na GPU 2 (sem Frame Gen; funciona em 1:1 como FSR Native AA ou escalando para a resolução de saída)
- **AMD FSR 3.1.6 2× Frame Gen (GPU 2)** (`framegen`) — FSR 3.1.6 2× FG + FSR 1.0 EASU/RCAS opcional na GPU 2
- **AMD FSR 3.1.6 Upscaling + 2× Frame Gen (GPU 2)** (`fsr_up_fg`) — Pipeline completo **FSR 3.1.6 SR → RCAS → FSR 3.1.6 2× FG** na GPU 2

### 2. Reamostragem automática de Depth & Motion Vectors na GPU 2 (`vodka_mgpu_offload.dll` ABI v6)
- Quando a GPU 1 usa DLSS/FSR/XeSS interno (ex.: `640×368` ou `848×480 → 1280×720`), `depth` e `motion vectors` chegam na resolução de renderização interna enquanto a cor chega em `1280×720`.
- A GPU 2 agora executa dois compute shaders ultraleves (`cs_resample_depth` nearest-neighbor sem vazamento de silhueta + `cs_resample_mv` bilinear) com ajuste exato de `vectors_scale`, garantindo 100% de compatibilidade com os SDKs do **XeSS 2.0** e **FSR 3.1.6** com custo zero na GPU 1 e zero bytes extras no PCIe.
- **Fallback automático em menus:** quando o jogo está em menus/telas de carregamento (sem depth/MV), o pipeline cai automaticamente para **FSR 1.0 EASU + RCAS** sem tela preta, mantendo o HUD separado e nítido na resolução de saída.

### 3. Captura de Depth/MV sem FG + UI separada + F9 atualizado
- `dlssfg::dispatched` agora captura depth + MV diretamente nos buffers cross-adapter também nos modos **Upscaling-only** (`xess_up` e `fsr_up`).
- O HUD/minimap é copiado em plano separado e composto **após** o XeSS 2.0 / FSR 3.1.6 SR na GPU 2, evitando ghosting temporal no texto e ícones.
- O overlay **F9** agora exibe `XeSS2 1920x1080`, `FSR3 1920x1080`, `XeSS2 Native`, `FSR3 Native` ou `FSR1 1920x1080` conforme o modo ativo.

## Arquivos incluídos no pacote (`aperol-spritz-mgpu-v3.6.zip`)
- `crates/vodka-mgpu-offload/{Cargo.toml,src/lib.rs}` (ABI v6)
- `crates/larp-gpu/src/{lib.rs,mgpu_offload.rs,xess.rs,fsr.rs,ffx.rs,fsrfg.rs,dlssfg.rs,xefg.rs,host.rs,overlay.rs,overlay/perf.rs}`
- `launcher/src-tauri/src/{config.rs,process.rs,settings.rs}`
- `launcher/src/{types.ts,controls.ts,main.ts}`

## Como instalar e compilar
1. Extraia `aperol-spritz-mgpu-v3.6.zip` por cima de `C:\Users\Casa\Desktop\Gemini Recomp\vodka-0.5.4\` substituindo os arquivos.
2. Compile **com o launcher** (sem `-SkipLauncher`):
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1
   ```
