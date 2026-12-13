# Aperol Spritz MultiGPU — v3.4 (Bloco A: Performance na GPU 1 + Desacoplamento Total)

Guia de consulta das otimizações do **Bloco A** aplicadas sobre a v3.3-fix7 (pacote cumulativo pronto para substituir diretamente sobre a v3.3-fix6 ou v3.3-fix7).

> [!IMPORTANT]
> **ABI v4:** `ABI_VERSION` / `EXPECTED_ABI` subiu de `3` para `4`. Recompile **ambos** (`vodka_mgpu_offload.dll` e `vodka.exe`) juntos via `.\build-mgpu.ps1 -SkipLauncher`.

---

## 1. O que mudou no Bloco A (6 arquivos `.rs`)

| Melhoria | Arquivos | Ganho prático |
|---|---|---|
| **1. Dedicated `COPY` DMA Queue na GPU 2** | `vodka-mgpu-offload/src/lib.rs` | As cópias PCIe (`cross-adapter → VRAM da A400`) agora rodam na fila `D3D12_COMMAND_LIST_TYPE_COPY` dedicada da RTX A400, em paralelo aos motores 3D/Compute de Frame Gen, encadeadas via `sec_copy_fence`. |
| **2. Ring completo de texturas VRAM na GPU 2** | `vodka-mgpu-offload/src/lib.rs` | `sec_depth`, `sec_vectors`, `sec_kept`, `sec_generated` e `sec_ui` agora são **por slot do ring (3×)**, permitindo overlap real entre cópia DMA do frame N+1 e FG/Present do frame N sem sobrescrever texturas em voo. |
| **3. Worker Thread Assíncrona de Present (`mgpu-xess-worker`) + Mutex livre durante `Present()`** | `mgpu_offload.rs`, `host.rs`, `xefg.rs`, `vodka-mgpu-offload/src/lib.rs` | A thread principal do jogo sinaliza `p2s_primary` logo após GPU 1, enfileira o frame (limite estrito de 2 em voo `< 3` slots) e **volta imediatamente para renderizar o próximo frame na RTX 3050**, sem ficar bloqueada esperando `Present()` / `libxess_fg.dll` na A400. O mutex `ENGINE` é liberado antes de `swap_chain.Present()` em todos os modos (inclusive FSR e pacer). `wait_idle()` drena a fila antes de qualquer `ResizeBuffers`. |
| **4. Early Direct Cross-Adapter Copy de Depth + Motion Vectors** | `dlssfg.rs`, `mgpu_offload.rs`, `host.rs`, `vodka-mgpu-offload/src/lib.rs` | Em `dlssfg::dispatched` (meio do frame, logo após o upscaler), `depth` e `vectors` são copiados **uma única vez** direto para o `cross_pool` compartilhado — eliminando a textura intermediária `InputCopies` (~30–60 MB de VRAM na 3050), cortando 50% da banda de cópia de depth/MV e fazendo a transferência PCIe acontecer enquanto a 3050 ainda executa pós-processamento. Funciona tanto para **XeSS-FG 2×** quanto para **FSR 3.1.6 2×** (com fallback automático no frame 0 / Single-GPU intacto). |
| **5. Per-ring Scratch RT na GPU 1** | `mgpu_offload.rs`, `host.rs`, `dlssfg.rs` | `PRIMARY_SCRATCH_RING` (3 slots indexados por `ring_idx`) elimina hazard quando `p.ahead` tem >1 frame de UI em voo na RTX 3050. |
| **6. Telemetria real da GPU 2 no F9** | `vodka-mgpu-offload/src/lib.rs`, `mgpu_offload.rs`, `overlay/perf.rs` | No modo XeSS-FG, uma micro command list (`post_cmd`) grava `EndQuery` + `ResolveQueryData` **após** `swap_chain.Present()`, medindo pela primeira vez o tempo real de inferência do XeSS-FG na RTX A400. O overlay F9 Full também passa a exibir **`PCIe 2` (`MB/frame`)**. |

---

## 2. Como aplicar e compilar (PowerShell)

Na raiz do repositório:
```powershell
Expand-Archive -Path "$HOME\Downloads\aperol-spritz-mgpu-v3.4-bloco-a.zip" -DestinationPath . -Force
.\build-mgpu.ps1 -SkipLauncher
```
*(Se o Windows bloquear a execução de scripts: `powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1 -SkipLauncher`.)*

---

## 3. Variáveis de ambiente para benchmark A/B (opcionais)

Tudo já vem **ligado por padrão**. Se quiser comparar desempenho com/sem alguma otimização sem recompilar:
```powershell
# Desliga apenas a worker thread assíncrona de Present (volta a rodar síncrono):
$env:LARP_MGPU_ASYNC_PRESENT = "0"

# Desliga apenas o Early Direct Cross-Copy de depth/MV (volta à cópia dupla):
$env:LARP_MGPU_EARLY_COPY = "0"
```

> [!TIP]
> **Dica do log anterior:** teste também trocar o **Upscaler (GPU 1)** de `XeSS` (DP4a) para **`DLSS`** (Tensor Cores nativos da RTX 3050) mantendo **XeSS-FG 2×** na RTX A400 — essa combinação costuma somar +3 a +6 ms de folga na RTX 3050 junto com o Bloco A.
