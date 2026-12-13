# Aperol Spritz MultiGPU v4.1.1 (Hotfix de Qualidade do Bypass + Jitter Real na GPU 2)

Hotfix cirúrgico em cima da **v4.1** baseado no benchmark A/B real (`RTX 3050` + `RTX A400`) que mediu exatamente `+3.3 ms` e `-200 MB VRAM` de economia no Bypass e identificou a causa da perda de qualidade no modo escalado e do serrilhado no modo Native 1:1.

## O que mudou na v4.1.1

### 1. Trava Automática do Bypass para Modo Native 1:1 (`render == upscale`)
- **Arquivos:** `crates/larp-gpu/src/mgpu_offload.rs`, `crates/larp-gpu/src/dlss.rs`
- Agora o **GPU 1 Upscaler Bypass** só entra em ação quando o jogo renderiza em **1:1 Native** (`render == upscale`, ex.: `960x540 > 960x540` ou `1280x720 > 1280x720`), onde o blit faz cópia exata 1:1 sem borrado bilinear.
- Se você trocar o modo para **`Quality` / `Balanced` / `Performance`** (`render < upscale`, ex.: `848x480 > 1280x720`), o Bypass **pausa automaticamente** (`mgpu-offload v4.1.1: GPU 1 upscaler bypass auto-paused for scaled mode`) e deixa o **DLSS / FSR / XeSS** da GPU 1 reconstruir a imagem com nitidez máxima — mantendo **100% da DMA Copy Queue + High-Res Pacer + MMCSS** da v4.1 ativos!
- O indicador **`BP`** no overlay `F9` agora só aparece quando o Bypass está realmente ativo naquele frame (`bypass_live()`).
- *(Override avançado: `LARP_MGPU_BYPASS_ALLOW_SCALED=1` força o comportamento antigo se desejado.)*

### 2. Repasse do *Halton Jitter* Real da Câmera para a GPU 2 (`XeSS 2.0` e `FSR 3.1.6`)
- **Arquivos:** `crates/larp-gpu/src/mgpu_offload.rs`, `crates/larp-gpu/src/dlss.rs`, `crates/larp-gpu/src/xess.rs`, `crates/larp-gpu/src/fsr.rs`, `crates/larp-gpu/src/dlssfg.rs`, `crates/larp-gpu/src/host.rs`
- Na v4.1, o Bypass zerava o jitter da câmera (`0, 0`), deixando o `XeSS 2.0` / `FSR 3.1` na GPU 2 sem sub-pixel samples para fazer Anti-Aliasing Temporal (TAA) nem resolver cabelo/folhagem/reflexos pontilhados.
- Na **v4.1.1**, quando o Bypass 1:1 está ativo **e** a GPU 2 está rodando **SR Temporal (`XeSS Up`, `XeSS Up + FG`, `FSR Up`, `FSR Up + FG`)**:
  - `dlss::query` mantém a sequência **Halton(2, 3)** ativa com contagem de fases calculada para a razão real `resolução_GPU1 → resolução_GPU2` (ex.: `18` fases para `720p → 1080p`, `32` fases para `540p → 1080p`);
  - O offset exato de jitter (`jitter`) e `vectors_jittered` são encaminhados via `SrFrameMeta` até `xess::execute_secondary` e `fsr::execute_secondary` na GPU 2;
  - A GPU 2 recebe **pixels 1:1 nítidos + jitter Halton real + Depth + Motion Vectors** e executa **TAA completo + Upscaling temporal** em um único passo (zero custo de DLSS na GPU 1!).
- Quando o Bypass **não** está ativo (DLSS/FSR/XeSS já rodou na GPU 1), a GPU 2 continua recebendo `jitter = [0.0, 0.0]` para nunca aplicar des-jitter duplo.
- Em modos **FG-only** (sem SR temporal na GPU 2), o Bypass zera o jitter automaticamente para a imagem nunca tremer. *(Override: `LARP_MGPU_BYPASS_JITTER=0` desliga o repasse.)*

### 3. Sanitização HDR (`NaN`/`Inf`) + Barreira UAV no `BypassBlit`
- **Arquivo:** `crates/larp-gpu/src/mgpu_offload.rs`
- O compute shader `BYPASS_BLIT_HLSL` agora limpa qualquer pixel `NaN`, `+Inf`, `-Inf` ou negativo antes do Bloom/Auto-Exposure do jogo (`clamp(rgb, 0.0, 65000.0)` e `clamp(a, 0.0, 1.0)`), evitando flashes ou quadrados pretos em reflexos/água no modo Bypass.
- Adicionada barreira `D3D12_RESOURCE_BARRIER_TYPE_UAV` logo após o `Dispatch` no `dst` para visibilidade imediata em passes compute subsequentes.

### 4. Alertas Inteligentes no Launcher (`Aperol Spritz`)
- **Arquivos:** `launcher/src/controls.ts`, `launcher/src/main.ts`
- O aviso **"Double Temporal Pass Detected"** agora só sugere ligar o Bypass quando o modo da GPU 1 está em **`Native`**.
- Se o Bypass estiver ligado com `Quality`/`Balanced`/`Performance`, o Launcher exibe o aviso claro **"GPU 1 Bypass Auto-Paused (Scaled Mode)"** explicando que o DLSS/FSR da GPU 1 continuará ativo para manter a nitidez.

---

## Como aplicar e compilar (no PC de compilação)

```powershell
cd "C:\Users\William\Desktop\Gemini Recomp\Aperol-Spritz"
Expand-Archive -Path "$env:USERPROFILE\Downloads\aperol-v4.1.1.zip" -DestinationPath "." -Force
powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1
```

## O que testar no PC de testes (RTX 3050 + RTX A400)

1. **Teste Ouro 1 (Native 1:1 + Bypass + Jitter Real na GPU 2):**
   - Resolução: **`1280x720`** (ou **`960x540`** para máximo FPS!), Upscaler: **`DLSS`**, Modo: **`Native`**, **Bypass GPU 1: `LIGADO`**, GPU 2: **`XeSS Up + FG → 1920x1080`**.
   - Procure no log:
     - `mgpu-offload v4.1.1: GPU 1 upscaler bypass active (... jitter_forwarded=true)`
     - `mgpu-offload v4.1.1: GPU 2 XeSS 2.0 receiving forwarded Halton camera jitter for temporal AA`
   - Veja se o serrilhado/pontilhado do Modo 1 sumiu e se o ganho de **+3–4 FPS base + ~200–400 MB VRAM** continua firme!
2. **Teste Ouro 2 (Auto-Pause em modo escalado):**
   - Com o Bypass **ainda LIGADO**, mude só o Modo para **`Quality`** (`848x480 → 1280x720`).
   - O log deve mostrar `GPU 1 upscaler bypass auto-paused for scaled mode`, o `BP` some do overlay e o casco do barco (`LN 7402 27`) fica 100% nítido via DLSS Quality!
