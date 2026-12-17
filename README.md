# CaipiVodka MultiGPU (`v4.3.0`)

**CaipiVodka MultiGPU** é um fork focado em **offload Multi-GPU em DirectX 12**, estabilidade de produção e telemetria avançada em tempo real. Ele permite dividir a carga gráfica entre duas placas de vídeo no Windows — deixando a **GPU 1** dedicada à renderização principal do jogo enquanto a **GPU 2** assume **Super Resolution temporal (Intel XeSS 2.0 / AMD FSR 3.1.6)**, **Frame Generation 2× (XeSS-FG / FSR-FG)**, **Async Frame Warp**, **RCAS Sharpening** e **apresentação na tela via fila DMA dedicada**.

---

## Destaques da versão `v4.3.0`

### Arquitetura Multi-GPU validada em hardware real
- **Offload completo em duas GPUs D3D12** com transferência cross-adapter via fila dedicada `D3D12_COMMAND_LIST_TYPE_COPY` (DMA) e anel triplo sincronizado por fence (`vodka_mgpu_offload.dll` + `larp-gpu`).
- **Correção definitiva de cópia de Depth na GPU 2 (`AUD-002`):** recursos de profundidade de plano único (`D32_FLOAT` / `D16_UNORM`) são criados sem `ALLOW_DEPTH_STENCIL` para cópia 100% compatível na `Copy Queue`, enquanto formatos multi-plano (`D24S8` / `D32S8`) seguem automaticamente pela fila `DIRECT`, eliminando riscos de `DEVICE_REMOVED`.
- **Sincronização estrita da Copy Queue na DLL (`AUD-009`):** gravação e espera explícita de `copy_cmd.fence_val` antes de qualquer `Reset()` do `CommandAllocator` na GPU 2.
- **GPU 1 Upscaler Bypass com fallback seguro (`AUD-004`):** em modo `Native` (`1:1`), a GPU 1 pula o upscaler neural e executa apenas um *compute blit* HDR sanitizado (`< 0.1 ms`), encaminhando o *Halton camera jitter* para o upscaler temporal da GPU 2; em modos escalados ou falha de blit, o contexto FSR/XeSS de fallback assume automaticamente sem tela preta.
- **Encerramento limpo do runtime Multi-GPU (`AUD-013`):** drenagem das filas DMA/worker e chamada a `vodka_mgpu_shutdown()` no encerramento do processo.

### Novo HUD de Performance (F9) e Diagnóstico Preventivo
- **Fonte mais nítida (`Consolas` Regular/Bold):** eliminação do efeito "borrado/grosso" em células pequenas com hinting GDI nativo, ajuste proporcional (`0.80×`), clamping horizontal e curva gamma no alpha (`pow 0.76`).
- **Identidade visual clara por GPU:**
  - Gráfico principal de *frame pacing* da **GPU 1** em **verde** (hitches destacados em vermelho coral).
  - Gráfico de carga da **GPU 2** em **amarelo** (sobrecarga `>= 90%` em vermelho coral).
  - Barra de compilação de shaders no topo e indicador `compiling` em **verde**.
- **Correções no F9:** removida a linha `Render` duplicada no modo Full e corrigido o cálculo do FPS de 1 segundo para usar a janela completa (`self.minute`), mantendo precisão mesmo acima de 128 FPS.
- **Avisos preventivos integrados (`Warn` no F9 + `WARN` no log):**
  - Detecta quando o jogo está em `Game Default (TAAU)` sem enviar Depth/Motion Vectors para a GPU 2 (`No Depth/MV (disable TAAU)`).
  - Detecta *downscale* acidental quando `output_res` está menor que a resolução do jogo (`Down WxH>WxH`).

### Launcher CaipiVodka, Auto-Updater e Build Pipeline
- **Proteção contra seleção inválida de GPU (`AUD-006`):** a GPU 1 (`index 0`) fica bloqueada no seletor de GPU 2 da interface, com alerta visual e proteção de fallback para single-GPU no `Runner::start` caso o LUID salvo coincida com a GPU primária.
- **Recomendação automática de runtimes (`AUD-010`):** o plano de runtimes do launcher recomenda automaticamente os binários **XeSS** ou **FSR** conforme o `offloadMode` escolhido.
- **Auto-updater seguro (`AUD-005`, `AUD-008`, `AUD-013`):**
  - Preserva o nome canônico `CaipiVodka.exe` nas atualizações sem duplicar `vodka-launcher.exe`.
  - Garante o empacotamento de `shader-replace/*.dxil` no `vodka-win64.zip` e valida integridade SHA-256 antes da publicação.
  - Link oficial de releases apontando para `williamaubin/caipi-vodka`.
- **Exportação automática para a Área de Trabalho:** `build-mgpu.ps1` agora copia automaticamente `CaipiVodka-MultiGPU-v<versão>.zip` e `SHA256SUMS-v<versão>.txt` para a Área de Trabalho ao concluir o build.

---

## Benchmark validado em hardware real (RTX 3050 6 GB + RTX A400 4 GB)

Testes conduzidos em hardware físico real com monitor conectado à GPU 2 (`NVIDIA RTX A400`) e renderização do jogo na GPU 1 (`NVIDIA GeForce RTX 3050`), utilizando build `0.7.6` / `v4.3.0` sem erros D3D12 e sem `DEVICE_REMOVED`:

| Cenário | Pipeline | Resolução de Saída | FPS Base (Apresentado) | Carga GPU 2 / PCIe / VRAM 2 | VRAM GPU 1 (Estouros) |
| :--- | :--- | :---: | :---: | :---: | :---: |
| **Baseline Single-GPU** | RTX 3050 (DLSS Native + FSR-FG 2×) | `1280×720` | `19 (38) fps` · `52.1 ms` | — | `4.9 / 5.1 GB` (`over_target=11`) |
| **Multi-GPU `xess_up_fg` (Balanced)** | DLSS `736×416→720p` + GPU 2 XeSS 2.0 + XeSS-FG 2× + FW 2 | **`1600×900`** | **`27 (53) fps`** · `37.7 ms` | `32%` · `9.5 MB/f` · `0.4 / 3.3 GB` | **`4.3 / 5.1 GB`** (`over_target=0`) |
| **Multi-GPU `fsr_up_fg` (Balanced)** | DLSS `736×416→720p` + GPU 2 FSR 3.1.6 + FSR-FG 2× + FW 2 | **`1600×900`** | `19 (39) fps` · `51.7 ms` *(cena diurna 9.5k draws)* | `23%` · `9.5 MB/f` · `0.3 / 3.3 GB` | **`4.6 / 5.1 GB`** (`over_target=0`) |
| **Multi-GPU `xess_up_fg` + Bypass (`Native`)** | GPU 1 Compute Blit 1:1 + Halton Jitter → GPU 2 XeSS 2.0 Ultra Quality + XeSS-FG 2× + FW 2 (`-38.7 ms` em `0.37 ms`) | **`1600×900`** (+56% pixels) | **`20 (41) fps`** · `48.8 ms` *(picos `43.4 fps`)* | `26%` · `14.1 MB/f` · `0.4 / 3.3 GB` | **`4.8 / 5.1 GB`** (`over_target=0`) |

> **Destaque:** com **GPU 1 Upscaler Bypass** em `1280×720 Native`, o Multi-GPU superou o baseline single-GPU tanto em FPS base quanto em FPS apresentado **entregando saída em `1600×900`**, zerou estouros de orçamento de VRAM na RTX 3050 e manteve o Frame Warp assíncrono ativo na RTX A400 (`depth=true`).

---

## Modos Multi-GPU suportados

| Modo (`LARP_OFFLOAD_MODE`) | Upscaling na GPU 2 | Frame Generation na GPU 2 | Async Frame Warp |
| :--- | :--- | :--- | :---: |
| `xess_up_fg` *(recomendado)* | Intel XeSS 2.0 SR + RCAS | Intel XeSS-FG 1.3.1 (2×) | Sim |
| `fsr_up_fg` | AMD FSR 3.1.6 SR + RCAS | AMD FSR-FG 3.1.6 (2×) | Sim |
| `xess_up` | Intel XeSS 2.0 SR + RCAS | Desligado | Sim |
| `fsr_up` | AMD FSR 3.1.6 SR + RCAS | Desligado | Sim |
| `xessfg` | FSR1 EASU/RCAS | Intel XeSS-FG 1.3.1 (2×) | Sim |
| `framegen` | FSR1 EASU/RCAS | AMD FSR-FG 3.1.6 (2×) | Sim |

---

## Configuração recomendada para Multi-GPU

1. **Monitor na GPU 2:** para menor latência e melhor eficiência de barramento PCIe, conecte o monitor à GPU secundária (GPU 2) e mantenha o jogo renderizando na GPU principal (GPU 1).
2. **Upscaler do jogo:** selecione **`DLSS`**, **`FSR`** ou **`XeSS`** nas configurações — **não use `Game Default (TAAU)`** com Multi-GPU, pois o TAAU nativo não expõe Depth e Motion Vectors para Frame Generation e Frame Warp.
3. **Resolução (`game_res < output_res`):** configure a resolução interna do jogo menor que a resolução de saída da GPU 2 (ex.: jogo em `1280×720` e `output_res` em `1600×900` ou `1920×1080`).
4. **GPU 1 Upscaler Bypass:** para ativar o Bypass completo (`SR 2: ... BP`), use `upscaler_mode = Native` (1:1). Em modos escalados (`Quality` / `Balanced` / `Performance`), o Bypass pausa automaticamente com segurança e delega o primeiro estágio ao upscaler da GPU 1.

---

## Qualidade e Testes Automatizados

Build validada com **zero erros** e **zero warnings** nos alvos de teste:

- **`larp-gpu` (`cargo test -p larp-gpu --lib`):** `1182 passed; 0 failed`
- **`vodka-mgpu-offload` (`cargo test -p vodka-mgpu-offload`):** `3 passed; 0 failed`
- **`larp-launcher` (`cargo test` em `launcher/src-tauri`):** `317 passed; 0 failed`
- **Frontend (`pnpm build` — TypeScript + Vite):** `0 errors`

---

## Como compilar no Windows

### Pré-requisitos
- Rust (toolchain MSVC + Visual Studio Build Tools)
- Node.js 22+ e `pnpm`

### Compilação completa (Core + DLL Multi-GPU + Launcher + Pacote ZIP)

```powershell
powershell -ExecutionPolicy Bypass -File .uild-mgpu.ps1
```

Os artefatos são gerados em `dist-mgpu-test\` (`vodka.exe`, `vodka_mgpu_offload.dll`, `CaipiVodka.exe`, `shader-replace\`, `vodka-win64.zip` e `SHA256SUMS.txt`) e uma cópia pronta para teste/distribuição (`CaipiVodka-MultiGPU-v4.3.0.zip`) é exportada automaticamente para a **Área de Trabalho**.

---

## Publicação de Release (Mantenedores)

Na branch `caipi-mgpu`, após commit explícito e árvore Git limpa:

```powershell
powershell -ExecutionPolicy Bypass -File .\publish-caipivodka-release.ps1 -Version 4.3.0
```

O script valida o `SHA256SUMS.txt`, verifica a presença de `shader-replace/*.dxil` no `vodka-win64.zip`, confirma o repositório/branch, impede sobrescrita de tags existentes e publica a tag + release no GitHub com as notas de `RELEASE-NOTES-v4.3.0.md`.
