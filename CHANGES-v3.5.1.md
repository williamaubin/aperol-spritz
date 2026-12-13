# Aperol Spritz MultiGPU — v3.5.1

## O que mudou nesta versão

### 1. Worker assíncrona na GPU 2 para **FSR 3.1.6 Frame Gen** (e modo Plain)
Aplicamos ao modo **FSR-FG** (e aos presents *plain* em menus/loading) a mesma arquitetura de worker dedicada que já estava rodando no **XeSS-FG**:
- **Worker FIFO unificada (`mgpu-present-worker`)** em [`crates/larp-gpu/src/mgpu_offload.rs`](file:///home/antigravity/workspace_src/crates/larp-gpu/src/mgpu_offload.rs): todos os presents na GPU 2 (`XeSS-FG`, `FSR-FG`, `PresentKept` do pacer e `Plain` de menus) agora passam em ordem estrita FIFO por uma única thread dedicada, com limite de 2 slots em voo (`MAX_ASYNC_IN_FLIGHT = 2 < RING_LEN = 3`).
- **Zero stall na GPU 1 com FSR-FG** em [`crates/larp-gpu/src/dlssfg.rs`](file:///home/antigravity/workspace_src/crates/larp-gpu/src/dlssfg.rs):
  - A thread de present da GPU 1 agora apenas grava a cópia pequena da cena/UI, sinaliza `p2s_primary` imediatamente atrás da lista de cópia, enfileira o `FsrFgAsyncJob` e **volta imediatamente para o jogo** começar o próximo frame.
  - A GPU 2 executa em paralelo: cópia DMA na fila `COPY` → **FSR 1.0 EASU + RCAS** → **FSR 3.1.6 Frame Generation** → composite + overlay F9/F10 → `swap_chain.Present()`.
  - O `pacer` enfileira `PresentKept` na mesma worker FIFO (sem bloquear a thread do pacer nem competir pelo swap chain), pulando automaticamente se o `submit_fg` anterior tiver caído no fallback.
- **Proteção de fence do `present_kept`** em [`crates/vodka-mgpu-offload/src/lib.rs`](file:///home/antigravity/workspace_src/crates/vodka-mgpu-offload/src/lib.rs): `vodka_mgpu_present_kept` agora atualiza `engine.ring[kr].cmd.fence_val` para garantir que `begin_frame()` na GPU 1 nunca sobrescreva `sec_kept_out` / `sec_ui` enquanto a GPU 2 ainda estiver lendo o frame real.
- **Present *plain* assíncrono** em [`crates/larp-gpu/src/host.rs`](file:///home/antigravity/workspace_src/crates/larp-gpu/src/host.rs): transições entre jogo e menus nunca concorrem com o `Present()` da worker.
- **Log claro do FSR1 EASU** em `output_size_for`: informa uma vez no início se o EASU está escalando (`1280x720 -> 1920x1080`) ou em `1:1` (pulado).

### 2. Menu de resoluções ordenado do menor para o maior + remoção de presets rejeitados pelo jogo
- **Por que `960x540` e `1024x576` derrubavam o FPS:** o executável Xbox do jogo só possui 5 presets internos de resolução (`1280x720`, `1664x936`, `1920x1080`, `2560x1440`, `3840x2160`) mapeados em `crates/larp-game/src/settings.rs`. Qualquer valor fora dessa tabela era rejeitado por `larp_hle::settings`, fazendo o jogo voltar silenciosamente para `1920x1080` na GPU 1.
- [`launcher/src-tauri/src/settings.rs`](file:///home/antigravity/workspace_src/launcher/src-tauri/src/settings.rs): removidos `960x540` e `1024x576` e **ordenadas** todas as resoluções do menor para o maior (`1280×720 → 1664×936 → 1920×1080 → 2560×1440 → 3840×2160`).
- [`launcher/src-tauri/src/config.rs`](file:///home/antigravity/workspace_src/launcher/src-tauri/src/config.rs): migração automática no `Config::load` (quem tinha `960x540` ou `1024x576` salvo é migrado para `1280x720` sem erro).
- [`launcher/src/controls.ts`](file:///home/antigravity/workspace_src/launcher/src/controls.ts): descrição mais clara em **Resolution** explicando que é a resolução de saída da GPU 1 (`1280×720` mínimo do jogo; usar DLSS Perf + GPU 2 Output Resolution para render interno menor e tela maior).

## Como aplicar e compilar (PowerShell)

```powershell
cd "C:\Users\Casa\Desktop\Gemini Recomp\vodka-0.5.4"
Expand-Archive -Path "$env:USERPROFILE\Downloads\aperol-spritz-mgpu-v3.5.1.zip" -DestinationPath . -Force
powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1
```

*(Como o launcher também foi atualizado, rode o `build-mgpu.ps1` **sem** `-SkipLauncher`.)*
