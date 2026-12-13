# Aperol Spritz MultiGPU — v3.7 (VRAM Heap Compaction para GPUs de 6–8 GB)

## Novidades da v3.7

### 1. Compactação de Heaps de VRAM na camada de tradução (`heaps.rs` + `texheap.rs`)
Ataca diretamente o **`~1,0 GB` de `heaps' free space`** que fazia placas de 6 GB (como a RTX 3050) derramarem **1,3 GB para a RAM (`shared VRAM`)** via PCIe:
- **[`heaps.rs`](crates/larp-gpu/src/heaps.rs):** reduz o tamanho dos heaps `Kind::Card` (`D3D12_HEAP_TYPE_DEFAULT` na VRAM da GPU 1) de **128 MiB fixos** para **32 MiB** (em GPUs ≤ 6,5 GB / `ultra`) ou **64 MiB** (8 GB / `compact`), mantendo os heaps de RAM do PC (`Upload`, `ReadBack`, `Shared`) em 128 MiB sem perda de velocidade. Também antecipa a liberação de heaps ociosos (`trim_idle_card_spare` a partir de 80–85% do target e `1–2 s` de ociosidade).
- **[`texheap.rs`](crates/larp-gpu/src/texheap.rs):** ajusta automaticamente os blocos dos pools D3D12MA para **16 MiB** em GPUs ≤ 6,5 GB (ou **8 MiB** em `ultra`), cortando pela metade a fragmentação por pool de tamanho. Overrides manuais (`LARP_TEX_BLOCK_MB` e `LARP_BUF_HEAP_MB`) continuam funcionando normalmente.

### 2. Seletor **VRAM Heap Compaction** no Launcher (`Settings → Advanced`)
- **Auto** *(padrão)*: `16 MiB` texturas / `32 MiB` buffers em GPUs ≤ 6,5 GB; `32 / 64 MiB` em 8 GB; `64 / 128 MiB` em 10+ GB
- **Stock VODKA**: `32 / 128 MiB` (comportamento original para comparação A/B no F9)
- **Compact · 6–8 GB**: `16 / 64 MiB` (equilibrado, mínimo overhead de reciclagem)
- **Ultra-Compact · 4–6 GB**: `8 / 32 MiB` (máxima redução de `heaps' free space` e `shared VRAM`)

### 3. Inclui tudo da v3.6.1
- 7 modos simétricos de **XeSS 2.0** e **FSR 3.1.6** (Upscaling / 2× Frame Gen / Upscaling + 2× Frame Gen) na GPU 2, reamostragem GPU 2 de depth/MV, UI separada e fix do `main.ts`.

## Como instalar e compilar
1. Extraia `aperol-spritz-mgpu-v3.7.zip` por cima de `C:\Users\Casa\Desktop\Gemini Recomp\vodka-0.5.4\` substituindo os arquivos.
2. Compile **com o launcher** (sem `-SkipLauncher`):
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1
   ```
3. No log de inicialização, confira as duas novas linhas confirmando a compactação ativa:
   - `placed textures: ... (top block 16 MiB) compaction=auto`
   - `placed buffers: card heap policy active mode="auto (<=6.5 GiB)" card_heap_mb=32 max_placed_mb=16 spare_idle_ms=1500`
