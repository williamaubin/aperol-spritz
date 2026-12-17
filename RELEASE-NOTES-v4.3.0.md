# CaipiVodka MultiGPU v4.3.0 — Release Notes

A versão **v4.3.0** marca a consolidação completa da auditoria técnica do **CaipiVodka MultiGPU**, a **validação integral em hardware Multi-GPU real (`RTX 3050 + RTX A400`)** e uma grande reformulação visual e diagnóstica no **HUD de performance (F9)** e no pipeline de build/atualização.

---

## Novidades e Melhorias Principais

### 1. Estabilidade e Correções Críticas Multi-GPU (Auditoria `AUD-001` a `AUD-013`)
- **Cópia de Depth 100% segura na GPU 2 (`AUD-002`):** `sec_depth_copy_target` remove `D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL` para formatos de plano único (`D32_FLOAT` / `D16_UNORM`) na `Copy Queue` da GPU 2 e roteia formatos multi-plano (`D24S8` / `D32S8`) para a fila `DIRECT`, prevenindo `DEVICE_REMOVED`.
- **Sincronização de fence na Copy Queue da DLL (`AUD-009`):** `copy_cmd.fence_val` é registrado e aguardado antes de resetar `copy_cmd.allocator` em `vodka_mgpu_offload.dll`.
- **Fallback garantido no GPU 1 Upscaler Bypass (`AUD-004`):** mantém o contexto FSR/XeSS criado mesmo com Bypass habilitado, evitando tela preta quando o Bypass pausa automaticamente em modos escalados (`Quality` / `Balanced` / `Performance`) ou em caso de falha do blit.
- **Shutdown limpo da DLL Multi-GPU (`AUD-013`):** drenagem do DMA da GPU 1 e do worker da GPU 2 com chamada explícita a `vodka_mgpu_shutdown()` ao encerrar o jogo.
- **Guarda contra seleção da GPU 1 como GPU 2 (`AUD-006`):** impede na UI selecionar a GPU primária como secundária e reverte com segurança para single-GPU no `Runner::start` caso uma configuração antiga aponte para o mesmo LUID.

### 2. Novo Visual do HUD F9, Nitidez da Fonte e Diagnósticos Preventivos
- **Fonte muito mais nítida (`overlay/font.rs`):** priorização de **Consolas** com peso `Regular (400)` / `Bold (700)`, altura `0.80×`, clamping horizontal na célula e curva gamma (`pow 0.76`) no alpha GDI — eliminando letras grossas/entupidas em resoluções menores.
- **Cores distintas para GPU 1, GPU 2 e Shaders (`overlay/perf.rs`, `pipeline/make.rs`):**
  - Gráfico principal de *frame time* da **GPU 1** em **verde** (hitches em vermelho coral).
  - Gráfico de carga da **GPU 2** em **amarelo** (`>= 90%` em vermelho coral).
  - Barra de compilação de shaders no topo e status `compiling` em **verde**.
- **Correções no F9:** removida a linha `Render` duplicada no modo Full e corrigido o cálculo do FPS de 1 segundo para ler toda a janela de `self.minute`.
- **Avisos preventivos (`Warn` no F9 + `WARN` no log):**
  - Alerta quando `Game Default (TAAU)` bloqueia o envio de Depth/Motion Vectors para a GPU 2 (`No Depth/MV (disable TAAU)`).
  - Alerta em caso de *downscale* acidental (`game_res > output_res`, exibindo `Down WxH>WxH`).

### 3. Launcher, Auto-Updater e Pipeline de Release
- **Runtimes recomendados para Multi-GPU (`AUD-010`):** `runtimePlan.ts` sugere automaticamente `xess` ou `fsr` conforme o `offloadMode`.
- **Preservação do nome `CaipiVodka.exe` (`AUD-008`):** o auto-updater mantém `CaipiVodka.exe` sem criar `vodka-launcher.exe` duplicado.
- **Validação estrita do pacote de atualização (`AUD-005`, `AUD-007`):** `build-mgpu.ps1` inclui automaticamente `shader-replace/*.dxil` compilados no `vodka-win64.zip` e exporta uma cópia pronta para a Área de Trabalho (`CaipiVodka-MultiGPU-v4.3.0.zip`). `publish-caipivodka-release.ps1` exige árvore Git limpa e valida hash + `shader-replace` antes de publicar.
- **Identidade CaipiVodka (`AUD-013`):** título de janela `CaipiVodka MultiGPU`, links de release apontando para `williamaubin/caipi-vodka` e eliminação dos warnings de compilação em `larp-gpu` e `larp-launcher`.

---

## Validação em Hardware Real (RTX 3050 6 GB + RTX A400 4 GB)

| Modo | Resolução | FPS Base (Apresentado) | GPU 2 / PCIe | VRAM GPU 1 |
| :--- | :---: | :---: | :---: | :---: |
| Single-GPU (DLSS Native + FSR-FG 2×) | `1280×720` | `19 (38) fps` (`52.1 ms`) | — | `4.9 / 5.1 GB` (`over_target=11`) |
| Multi-GPU `xess_up_fg` (Balanced) | **`1600×900`** | **`27 (53) fps`** (`37.7 ms`) | `32%` · `9.5 MB/f` | **`4.3 / 5.1 GB`** (`over_target=0`) |
| Multi-GPU `fsr_up_fg` (Balanced) | **`1600×900`** | `19 (39) fps` (`51.7 ms`) | `23%` · `9.5 MB/f` | **`4.6 / 5.1 GB`** (`over_target=0`) |
| Multi-GPU `xess_up_fg` + Bypass (`Native`) | **`1600×900`** | **`20 (41) fps`** (`48.8 ms`) | `26%` · `14.1 MB/f` | **`4.8 / 5.1 GB`** (`over_target=0`) |

- **Suítes de testes automatizados:** `larp-gpu` (`1182/1182`), `larp-launcher` (`317/317`), `vodka-mgpu-offload` (`3/3`), frontend `tsc + vite` (`0` erros).

---

## Arquivos desta Release

- **`vodka-win64.zip`** — Pacote completo compatível com o auto-updater do CaipiVodka (`CaipiVodka.exe`, `vodka.exe`, `vodka_mgpu_offload.dll`, `shader-replace/`, `README.md`, `CHANGELOG.md`, `LICENSE`).
- **`SHA256SUMS.txt`** — Manifesto de integridade SHA-256 verificado antes do upload.
