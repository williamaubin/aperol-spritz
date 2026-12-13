# Aperol Spritz MultiGPU — v3.9 (Isolated Geometry Tile Heaps + Sparse Chunk Compaction)

## Problema diagnosticado nos logs da v3.8
Durante a transição da cutscene da Lucia (`VRAM 5.5/5.1 GB`, `geometry pieces 1.1 GB`) para a cena do barco (`geometry pieces 588 MB`), **`-540 MB`** de geometria foram liberados pelo jogo, mas **`heaps' free space` disparou de `762 MB` para `1.1 GB`** e a VRAM continuou presa em `5.1/5.1 GB` (`shared` subindo até `1.6 GB`).

**Causa raiz encontrada em `heaps.rs`, `sparse.rs` e `pieces.rs`:**
1. **Mistura de lifetimes no mesmo pool (`Kind::Card`):** `sparse.rs` alocava os chunks temporários de `4 MiB` de `Class::Geometry` dentro dos mesmos heaps `Kind::Card` (`32 MiB`) usados por buffers permanentes pequenos (`64 KiB`–`256 KiB` de `Copies` / `Bind` / `RayTracing`). Quando a cutscene terminava e devolvia `~540 MB` de chunks de geometria, quase todo heap de `32 MiB` ainda tinha 1 ou 2 buffers permanentes de `64 KiB` presos lá dentro (`h.empty() == false`), impedindo o D3D12 de devolver o heap ao Windows e travando `~400–500 MB` como `heaps' free space`.
2. **Granularidade grossa (`CHUNK = 4 MiB`):** em `pieces.rs`, um único buffer pequeno de `8 KiB` ainda vivo prendia um chunk inteiro de `4 MiB` no buffer reservado de `256 MiB`.
3. **Janela de ociosidade longa (`IDLE_US = 2.0 s`):** chunks de geometria já sem usuários ficavam mapeados por `2.0 s` antes do `UpdateTileMappings(NULL)` devolvê-los ao pool.

---

## Novidades da v3.9

### 1. Pool dedicado `Kind::CardTiles` para geometria esparsa ([`crates/larp-gpu/src/heaps.rs`](crates/larp-gpu/src/heaps.rs), [`crates/larp-gpu/src/sparse.rs`](crates/larp-gpu/src/sparse.rs))
- Criado o 5º pool de heaps em `heaps.rs`: **`Kind::CardTiles = 4`**, usado exclusivamente por `sparse::Class::Geometry` (enquanto `Class::Positions`, `Class::Structures` e buffers colocados continuam em `Kind::Card`).
- Como os heaps de `CardTiles` contêm **apenas chunks uniformes de streaming de geometria** (sem nenhum buffer permanente de `64 KiB` misturado), quando uma cutscene ou área do mapa descarrega, os heaps esvaziam **100%** e são imediatamente liberados de volta ao Windows.
- Tamanho dos heaps `CardTiles` (`tiles_heap_size`) escalado por `LARP_VRAM_COMPACTION`:
  - `Stock` / `Auto (10+ GiB)`: `128 MiB`
  - `Auto (<10 GiB)`: `32 MiB`
  - `Auto (<=6.5 GiB)` / `Compact` / `Ultra-Compact`: **`16 MiB`**
- `trim_idle_card_spare()` agora também recolhe o heap sobressalente ocioso de `Kind::CardTiles` sob pressão de VRAM.

### 2. Chunks de geometria menores por modo de compactação ([`crates/larp-gpu/src/pieces.rs`](crates/larp-gpu/src/pieces.rs))
- `geometry_chunk()` substitui o `CHUNK = 4 MiB` fixo na criação dos buffers reservados (`Sparse::new` em `State::new_buffer`):
  - `Stock` / `Auto (10+ GiB)`: `4 MiB` (inalterado)
  - `Auto (<10 GiB)` / `Compact`: **`2 MiB`**
  - `Ultra-Compact`: **`1 MiB`** (reduz em até 4× a VRAM presa por peças isoladas dentro dos buffers de `256 MiB`)

### 3. Desmapeamento rápido de chunks ociosos ([`crates/larp-gpu/src/sparse.rs`](crates/larp-gpu/src/sparse.rs))
- `idle_us()` escala o tempo de espera antes de desmapear chunks sem usuários:
  - `Stock` / `Auto (10+ GiB)`: `2000 ms` (inalterado)
  - `Auto (<10 GiB)` / `Compact`: **`1000 ms`**
  - `Ultra-Compact`: **`500 ms`**

### 4. Auditoria de `rr.rs` e `rt.rs`
- Verificado que `rr::ready()` já retorna `false` quando Ray Reconstruction está desligado (`asked() && dlss::rr_available() && !GIVEN_UP`) — nenhum bug de falso positivo na recuperação de `+448 MiB` da v3.8.
- `rt.rs` (`Positions` `1 MiB` e `Structures` `64 KiB`) permanece intencionalmente em `Kind::Card`, mantendo `Kind::CardTiles` 100% puro para geometria de streaming.

---

## Como instalar e compilar
1. Extraia `aperol-spritz-mgpu-v3.9.zip` em `C:\Users\Casa\Desktop\Gemini Recomp\vodka-0.5.4\` (substituindo os arquivos).
2. Execute:
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1
   ```
3. **Como validar no log / F9 (com `VRAM Compaction: Ultra-Compact`):**
   - Procure no log:
     - `placed buffers: card heap policy active ... card_heap_mb=32 tiles_heap_mb=16`
     - `pieces: sparse geometry chunk size active chunk_mb=1`
     - `sparse buffers: idle chunk unmap policy active idle_ms=500`
   - No painel **F9**, observe especialmente após transições de cutscene / mudança de área: `heaps' free space` deve cair drasticamente em vez de ficar travado em `1.1 GB`, liberando centenas de MB reais de VRAM na RTX 3050 e reduzindo o transbordo para `shared`.
