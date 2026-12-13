# Aperol Spritz MultiGPU — v3.8 (Multi-GPU VRAM Recovery + Early GPU Dispatch)

## Novidades da v3.8

### 1. Recuperação de `+448 MiB` de VRAM rápida na GPU 1 ([`crates/larp-gpu/src/cardmem.rs`](crates/larp-gpu/src/cardmem.rs))
- **Causa encontrada:** No VODKA stock, `cardmem::upscaler_on()` reserva `UPSCALER_ROOM = 512 MiB` do orçamento de colocação (`placement_cap`) na GPU 1 sempre que `dlssfg::generated_each() > 0` em placas `< 10 GiB`.
- Quando o **Aperol Spritz Multi-GPU** está ativo (sem Ray Reconstruction na GPU 1), o swap chain, o optical flow e os buffers de histórico de Frame Generation / Super Resolution ficam na **GPU 2 (RTX A400)** — a GPU 1 precisa apenas de ~24–40 MiB para as texturas compartilhadas de transferência.
- Antes, esses `512 MiB` retirados do `placement_cap` derrubavam o teto de buffers da RTX 3050 de `~3932 MiB` para `~3420 MiB`, empurrando `title memory copies` e `bind scratch` cedo demais para a RAM do sistema (`shared`), forçando a RTX 3050 a ler buffers quentes pelo PCIe.
- **Mudança:** Quando `mgpu_offload::is_active()` (e `!rr::ready()`), a reserva cai de `512 MiB` para `64 MiB` (`MGPU_OFFLOAD_ROOM`), devolvendo **`+448 MiB`** de VRAM GDDR6 para buffers quentes do jogo tanto na alocação inicial (`may_place`) quanto na promoção dinâmica (`placeline::mover`).
- **Log de confirmação esperado:**
  `card memory: multi-GPU offload active; GPU 1 frame-gen placement reserve reduced to keep hot buffers in VRAM stock_mb=512 mgpu_mb=64 reclaimed_mb=448`

### 2. Reserva de `texheap` alinhada ao modo de Compactação ([`crates/larp-gpu/src/cardmem.rs`](crates/larp-gpu/src/cardmem.rs), [`crates/larp-gpu/src/texheap.rs`](crates/larp-gpu/src/texheap.rs))
- `Figures::reserve()` no stock mantinha no mínimo `256 MiB` (`budget / 16 ≈ 307 MiB` em placa de 6 GB) de espaço livre retido nos heaps de texturas (`texheap`) mesmo com `Compact` / `Ultra-Compact`.
- Agora `texheap::compaction_mode()` é compartilhado com `cardmem.rs` e escala `Figures::reserve()` proporcionalmente:
  - `Stock`: `budget / 16` (`256–1024 MiB`, inalterado)
  - `Auto` (`<= 6 GiB` budget) / `Compact`: `budget / 24` (`160–512 MiB`, `~204 MiB` em 6 GB → **-103 MiB** de folga ociosa)
  - `Ultra-Compact`: `budget / 32` (`96–256 MiB`, `~153 MiB` em 6 GB → **-154 MiB** de folga ociosa, ainda com 19 blocos completos de 8 MiB de folga)

### 3. Despacho antecipado (`send as prepared`) em batches médios de gameplay ([`crates/larp-gpu/src/host/sendprep.rs`](crates/larp-gpu/src/host/sendprep.rs))
- No stock, `min_weight = 256` deixava `split_calls=0` durante o gameplay contínuo em CPUs com muitos núcleos (enquanto `preparing` gastava ~8,8 ms/frame).
- Novo padrão de `min_weight()` (ainda sobrescrevível via `LARP_SEND_AS_PREPARED_MIN_WEIGHT`):
  - `<= 12` threads: `512` (inalterado)
  - `13–16` threads: `128`
  - `> 16` threads: `64`
- Para batches médios (`weight < 256`), o corte é limitado automaticamente a no máximo **2 grupos** (`50% / 50%`, apenas +1 `ExecuteCommandLists`) para sobrepor trabalho da GPU 1 com o `preparing` da CPU sem fragmentar em micro-submissões. Batches pesados (`>= 256`) mantêm `parts()` completo (`3`).

### 4. Ajuste estético no overlay F9 ([`crates/larp-gpu/src/mgpu_offload.rs`](crates/larp-gpu/src/mgpu_offload.rs))
- Espaço simples antes de `RCAS` em `output_sr_label()`, garantindo separação limpa entre `SR 2` e `XeSS2 1920x1080 RCAS 100%` no painel F9 de 30 colunas.

## Como instalar e compilar
1. Extraia `aperol-spritz-mgpu-v3.8.zip` em `C:\Users\Casa\Desktop\Gemini Recomp\vodka-0.5.4\` (substituindo os arquivos).
2. Execute:
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1
   ```
3. **Como validar no log / F9:**
   - Procure no log: `GPU 1 frame-gen placement reserve reduced to keep hot buffers in VRAM ... reclaimed_mb=448`
   - Procure em `send as prepared`: `min_weight=64` e `split_calls > 0` / `ms_gained_per_frame` positivo durante o gameplay!
   - No F9 em `Ultra-Compact`, observe queda de `heaps' free space` (esperado cair de `~752 MB` para `~550–620 MB`) e de `shared` (menos buffers quentes expulsos para a RAM do PC).
