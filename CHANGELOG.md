# Changelog — CaipiVodka MultiGPU

Todas as mudanças notáveis do projeto são documentadas neste arquivo.

## [4.3.0] - 2026-12-16

### Adicionado
- Avisos preventivos no HUD F9 (`Warn`) e no log (`WARN`) para `Game Default (TAAU)` sem Depth/Motion Vectors na GPU 2 e *downscale* acidental (`output_res < game_res`).
- Exportação automática do ZIP compilado (`CaipiVodka-MultiGPU-v<versão>.zip` + `SHA256SUMS-v<versão>.txt`) para a Área de Trabalho em `build-mgpu.ps1`.
- Recomendação automática de runtimes XeSS/FSR no launcher conforme o modo Multi-GPU selecionado (`AUD-010`).
- Testes unitários dedicados na crate `vodka-mgpu-offload` (`AUD-011`) e regressão do nome canônico no auto-updater (`AUD-008`).
- Documentação completa (`README.md`, `CHANGELOG.md` e `RELEASE-NOTES-v4.3.0.md`).

### Alterado
- **HUD F9 (`overlay/perf.rs`, `overlay/font.rs`, `pipeline/make.rs`):**
  - Fonte TrueType mais nítida priorizando `Consolas` com peso `Regular`/`Bold`, altura `0.80×`, clamping na célula e ajuste gamma (`pow 0.76`).
  - Gráfico principal da GPU 1 em **verde** (hitches em vermelho coral) e gráfico da GPU 2 em **amarelo** (`>= 90%` em vermelho coral).
  - Barra de compilação de shaders no topo da tela e linha `compiling` sempre em **verde**.
- **Pipeline de release (`publish-caipivodka-release.ps1`):** exige árvore Git limpa (sem `git add -A`) e valida `shader-replace/*.dxil` + SHA-256 antes do push/tag (`AUD-007`).

### Corrigido
- **`AUD-001`:** restauração da suíte de testes de `larp-gpu` (`vram_rows`, `progress_panel`, `COLUMNS = 36`, cálculo de 1 segundo em `perf.rs` usando `self.minute`, teste TrueType em `overlay.rs`).
- **`AUD-002`:** remoção de `ALLOW_DEPTH_STENCIL` em texturas de depth de plano único copiadas na `Copy Queue` da GPU 2 e fallback para fila `DIRECT` em formatos multi-plano.
- **`AUD-004`:** preservação do contexto FSR/XeSS de fallback quando `GPU 1 Upscaler Bypass` pausa ou falha.
- **`AUD-005`:** empacotamento garantido de `shader-replace/*.dxil` em `dist-mgpu-test` e `vodka-win64.zip`.
- **`AUD-006`:** bloqueio de seleção da GPU 1 como GPU 2 no launcher e guarda de fallback no backend.
- **`AUD-008`:** preservação de `CaipiVodka.exe` no auto-updater sem criar `vodka-launcher.exe`.
- **`AUD-009`:** sincronização explícita de `copy_cmd.fence_val` antes do `Reset()` do alocador na DLL Multi-GPU.
- **`AUD-013`:** encerramento limpo da DLL (`vodka_mgpu_shutdown`), título `CaipiVodka MultiGPU`, links de release do fork e remoção de warnings em `larp-gpu` e `larp-launcher`.
- Remoção da linha `Render` duplicada no topo do HUD F9 (modo Full).

## [4.2.2] - 2026-12-16

### Alterado
- Primeira versão com identidade visual **CaipiVodka** (nome, logo, ícone, favicon, paleta padrão verde/ouro sobre azul-marinho profundo) e propriedade de releases/updater no repositório `williamaubin/caipi-vodka`.
