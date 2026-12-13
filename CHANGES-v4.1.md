# Aperol Spritz MultiGPU — v4.1 (GPU 1 Offload & Pacing Upgrade)

Base: **VODKA v0.7.0** + **Aperol Spritz Multi-GPU v4.0**

## Novidades da v4.1

### 1. GPU 1 Upscaler Bypass (Pass-through Compute Blit `< 0.1 ms`)
- Nova opção **`GPU 1 Upscaler Bypass (Pass-through)`** no launcher (`LARP_MGPU_BYPASS_UPSCALER=1`).
- Quando ativa junto ao Multi-GPU:
  - **Pula completamente** a rede neural pesada do DLSS/FSR/XeSS na GPU 1 (e evita até alocar os buffers/contextos do upscaler na GPU 1 — economizando **~2–4 ms/frame** na fila 3D e **~150–300 MB de VRAM** na RTX 3050 6 GB).
  - Executa um compute shader ultraleve (`cs_main`, `< 0.1 ms`, zero barreiras extras): cópia exata 1:1 (`Load`) quando `render == output` (ex.: `960×540` ou `1280×720` em modo **Native**) ou amostragem bilinear limpa do sub-retângulo ativo quando `render < output`.
  - Mantém o hook FidelityFX ativo entregando **Depth + Motion Vectors + Camera + Planes + FOV** intactos para a GPU 2 rodar **um único upscaling temporal puro (XeSS 2.0 ou FSR 3.1.6) + 2× Frame Generation**.
  - Retorna jitter `(0.0, 0.0)` em `QUERY_JITTER_OFFSET` por padrão (evita tremor em pós-processamento/reflexos na GPU 1 e casa 100% com o `jitter = [0, 0]` do SR na GPU 2; `LARP_MGPU_BYPASS_JITTER=1` permite testar com Halton jitter se desejar).
  - Indicador **`BP`** exibido na linha `SR 2` do overlay **F9** quando o bypass está ativo.

### 2. Fila DMA dedicada (`D3D12_COMMAND_LIST_TYPE_COPY`) na GPU 1
- Novo **`PrimaryDmaCopier`** em `mgpu_offload.rs` (ativo por padrão; `LARP_MGPU_DMA_COPY=0` desativa para testes A/B).
- Na apresentação (todos os caminhos: XeSS-FG, FSR-FG, Upscale-only e Plain):
  - A fila 3D principal da GPU 1 faz apenas um staging VRAM→VRAM de ~15 µs em um ring exclusivo de 3 slots (liberando o backbuffer do jogo imediatamente — zero risco de race condition).
  - A **Copy Queue dedicada** (`D3D12_COMMAND_LIST_TYPE_COPY`, prioridade `HIGH`) transfere os `14–16 MB/frame` (Color + UI) pelo barramento PCIe em paralelo enquanto o motor 3D da GPU 1 já começa a renderizar o **Frame N+1**, sinalizando o fence cross-adapter (`p2s_primary`) direto da Copy Queue.

### 3. Frame Pacer de alta precisão na GPU 2 + Prioridade MMCSS
- **`pacer()` do FSR-FG (`dlssfg.rs`):** substituído o `Condvar::wait_timeout` puro (jitter de ±2–15 ms no Windows) por espera híbrida usando **`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`** + micro-spin final de 250 µs fora do lock `PRESENTING` (`< 0.1 ms` de jitter; `LARP_HIGH_RES_PACER=0` volta ao modo legado).
- **Worker assíncrono da GPU 2 (`mgpu-present-worker`):** agora registra a thread com `frame_thread()` (Windows MMCSS Games priority), protegendo os `Present()` de XeSS-FG e FSR-FG contra atrasos de processos em segundo plano.

### 4. Launcher + Correção do `sync-upstream.ps1`
- Novo toggle **`GPU 1 Upscaler Bypass (Pass-through)`** na aba **Upscaling & Frame Generation → Multi-GPU Offload**.
- **Alerta inteligente de Duplo Upscaling:** quando a GPU 1 está rodando DLSS/FSR/XeSS e a GPU 2 também está em modo de upscaling temporal (`XeSS 2.0` / `FSR 3.1.6`), o launcher avisa e oferece um botão de 1 clique (**`Enable GPU 1 Bypass`**).
- **`scripts/sync-upstream.ps1`:** corrigido `Invoke-Git` e `Get-GitLines` para usar `$args` em vez de `[Parameter(ValueFromRemainingArguments = $true)]`, evitando que o PowerShell engula `-d` (como `-Debug`) ao rodar `sync-upstream.ps1 -Mode promote`.

## Arquivos incluídos (`aperol-v4.1.zip`)
- `CHANGES-v4.1.md`
- `crates/larp-gpu/src/mgpu_offload.rs`
- `crates/larp-gpu/src/dlss.rs`
- `crates/larp-gpu/src/host.rs`
- `crates/larp-gpu/src/dlssfg.rs`
- `launcher/src/types.ts`
- `launcher/src/controls.ts`
- `launcher/src/main.ts`
- `launcher/src-tauri/src/config.rs`
- `launcher/src-tauri/src/process.rs`
- `scripts/sync-upstream.ps1`

## Configuração recomendada para testar a v4.1 (RTX 3050 + RTX A400)
1. **Resolução do jogo (GPU 1):** `960×540` (ou `1280×720`)
2. **Upscaler (GPU 1):** `DLSS` (ou `FSR`) em modo **`Native`** + **`GPU 1 Upscaler Bypass` = ON**
   - *Alternativa para máximo FPS:* `1280×720` + `DLSS Balanced` (sem bypass) vs `960×540` + `Native` + `GPU 1 Bypass ON` — ótimo teste A/B!
3. **Multi-GPU Offload (GPU 2):** **`Intel XeSS 2.0 Upscaling + 2× Frame Gen (GPU 2)`**
4. **GPU 2 Output Resolution:** **`1920×1080`** · **Sharpening:** `Auto (40%)`
