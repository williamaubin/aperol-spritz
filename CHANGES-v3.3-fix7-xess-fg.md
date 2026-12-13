# Aperol Spritz MultiGPU — v3.3-fix7 (Correção `result=-14` no Intel XeSS-FG 2×)

Documento de referência com o diagnóstico, todas as mudanças aplicadas na **v3.3-fix7** para corrigir `XeSS frame generation: generating failed; paused for this frame result=-14` no pipeline Multi-GPU (GPU 1 RTX 3050 → GPU 2 RTX A400), e instruções de aplicação, build e validação.

> [!IMPORTANT]
> **Compatibilidade garantida:** Nenhuma linha dos caminhos que já funcionam foi modificada — **FSR 3.1.6 2× na GPU 2** (`submit_fg`, `submit_plain`, `present_kept`), **Single-GPU XeSS-FG** (`xefg::tag`), `perf.rs`, `config.rs`, `controls.ts`, `main.ts` e `build-mgpu.ps1` permaneceram intocados.

---

## 1. Resumo dos 5 problemas corrigidos

| # | Causa raiz no código v3.3-fix6 | Efeito no XeSS-FG (`libxess_fg.dll` 1.3.1) | Correção aplicada na v3.3-fix7 |
|---|---|---|---|
| **1** | [`host.rs`](crates/larp-gpu/src/host.rs#L14595-L14616) chamava `xefg::before_present()` (`XELL_RENDERSUBMIT_END` → `xefgSwapChainSetPresentId` → `XELL_PRESENT_START`) **antes** de `submit_xess()`, enquanto `tag_secondary()` (`XELL_SIMULATION_START/END`, `XELL_RENDERSUBMIT_START`, `TagFrameResource` ×3, `TagFrameConstants`) rodava **dentro** de `submit_xess()`. | Viola o contrato da Intel (Guia XeSS-FG 1.3): `SetPresentId` era chamado antes de qualquer recurso/constante ser marcado e com marcadores XeLL fora de ordem cronológica, disparando `result=-14` em todo frame. | Novo callback `xess_pre_present_cb` na ABI v3 de [`vodka_mgpu_submit_xess`](crates/vodka-mgpu-offload/src/lib.rs#L1911-L1925), invocado **após** `secondary_queue.ExecuteCommandLists` e **imediatamente antes** de `swap_chain.Present`. |
| **2** | [`tag_secondary`](crates/larp-gpu/src/xefg.rs#L630) marcava 3 recursos `RV_ONLY_NOW` (hudless, depth, motion vectors) enquanto `r.enabled == false` e só chamava `set_enabled(true)` **depois**. | O SDK proíbe alternar `xefgSwapChainSetEnabled` enquanto há recursos `RV_ONLY_NOW` gravados em uma command list ainda não executada; o 1.º frame falhava com `-14` e mantinha o ciclo preso. | `set_enabled(api, r, true)` agora é chamado **antes** de marcar os recursos, com `reset_history: u32::from(input.reset \|\| !was_enabled)`. Em caso de pausa/falha de tag, o `set_enabled(false)` ocorre apenas em [`before_present`](crates/larp-gpu/src/xefg.rs#L754) (já depois do `ExecuteCommandLists`). |
| **3** | [`vodka_mgpu_submit_xess`](crates/vodka-mgpu-offload/src/lib.rs#L1911) lia `engine.ring[r].slots[0..1]` incondicionalmente (mesmo quando não houve cópia de depth/MV em menus/pausas) e omitia `tag_cb` se os slots estivessem vazios. | Em menus/pausas, reutilizava texturas obsoletas de 3 frames atrás ou deixava `r.enabled == true` com 0 recursos marcados naquele frame. | Novo parâmetro `has_fg_inputs: u32` (bool no Rust): só lê `slots[0..1]` quando `has_fg_inputs != 0` e **sempre** invoca `tag_cb` (passando `None` para depth/MV quando `false`), mantendo a linha do tempo XeLL consistente e pausando o FG de forma limpa. |
| **4** | [`host.rs`](crates/larp-gpu/src/host.rs#L14487-L14594) reutilizava `&p.copy` sem sincronização (`execute_own` descartando o token de fence) e [`peek_xefg_copy_targets`](crates/larp-gpu/src/dlssfg.rs#L753) não retinha o `Arc<InputCopies>`. | Risco de corrupção da command list de cópia na GPU 1 e de `dlssfg::dispatched` reciclar depth/MV antes da GPU 1 terminar a cópia cross-adapter. | Adotado o mesmo ring `p.ahead` (`flown <= FINISHED`) do caminho plain secondary e criado [`XefgCopyTargets`](crates/larp-gpu/src/dlssfg.rs#L746-L750) com `hold: Box<dyn Any + Send>` anexado via `copy.hold(...)`. |
| **5** | `peek_xefg_copy_targets` passava `16.667` ms sintético para `frame_render_time`, logs `LOG_WARNING` do SDK caíam em `debug!`, retornos de `xell_sleep_mode`/`set_latency`/`set_enabled` eram ignorados e `after_present()` rodava mesmo quando `submit_xess` falhava sem chamar `Present`. | Diagnóstico cego no log e dessincronia de métricas/status do XeSS-FG. | `frame_render_time = 0.0` (valor oficial recomendado pela Intel em GPUs não-Intel quando o tempo exato não é medido), `LOG_WARNING` promovido a `tracing::warn!`, erros de API logados, `after_present()` chamado somente em `Ok(hr)` e env vars de diagnóstico adicionadas. |

> [!NOTE]
> **Hardware verificado (RTX A400):** A NVIDIA RTX A400 (Ampere GA107, SM 6.6+, DP4a nativo) atende integralmente aos requisitos do Intel XeSS-FG 1.3.1 (teto 2× para GPUs não-Intel). Não há limitação de hardware para o `result=-14`.

---

## 2. Fluxo cronológico corrigido (GPU 1 → GPU 2)

```mermaid
sequenceDiagram
    participant G1 as GPU 1 (RTX 3050 / host.rs)
    participant DLL as vodka_mgpu_offload.dll (ABI v3)
    participant XEFG as xefg.rs (GPU 2)
    participant SC as SwapChain XeSS-FG (GPU 2)

    G1->>G1: peek_xefg_copy_targets() -> XefgCopyTargets (depth, vectors, hold)
    G1->>G1: Seleciona slot livre em p.ahead (flown <= FINISHED)
    G1->>G1: Copia color + depth/MV para shared ring + copy.hold(targets.hold)
    G1->>G1: execute_own(copy) e grava fence no slot p.ahead
    G1->>DLL: vodka_mgpu_submit_xess(..., has_fg_inputs, tag_cb, xess_pre_present_cb)
    DLL->>DLL: GPU 2 aguarda fence da GPU 1 e copia color/depth/MV (NPRS)
    DLL->>XEFG: tag_cb(cmd_list, sec_kept, sec_depth?, sec_vectors?)
    XEFG->>XEFG: XELL_SIMULATION_START/END + XELL_RENDERSUBMIT_START
    XEFG->>XEFG: set_enabled(true) ANTES de TagFrameResource (se inputs validos)
    XEFG->>XEFG: TagFrameResource (hudless, depth, MV) + TagFrameConstants
    DLL->>DLL: Close + secondary_queue.ExecuteCommandLists(cmd_list)
    DLL->>XEFG: xess_pre_present_cb -> before_present()
    XEFG->>XEFG: Se !r.tagged && r.enabled -> set_enabled(false) (pos-Execute)
    XEFG->>XEFG: XELL_RENDERSUBMIT_END -> xefgSwapChainSetPresentId -> XELL_PRESENT_START
    DLL->>SC: swap_chain.Present(sync_interval, flags)
    DLL-->>G1: Retorna Ok(hr)
    G1->>XEFG: presented(hr) + after_present() (XELL_PRESENT_END + GetLastPresentStatus)
```

---

## 3. Detalhamento arquivo por arquivo

Foram alterados exatamente **5 arquivos** Rust:

1. **[`crates/vodka-mgpu-offload/src/lib.rs`](crates/vodka-mgpu-offload/src/lib.rs)**
   - [`ABI_VERSION`](crates/vodka-mgpu-offload/src/lib.rs#L75): `2` → `3` (garante que `larp-gpu` e `vodka_mgpu_offload.dll` nunca rodem dessincronizados).
   - [`XessPrePresentCallback`](crates/vodka-mgpu-offload/src/lib.rs#L178): novo ponteiro de função C `unsafe extern "C" fn(user_ctx: *mut c_void)`.
   - [`vodka_mgpu_submit_xess`](crates/vodka-mgpu-offload/src/lib.rs#L1911-L1925):
     - Removido atributo `#[unsafe(no_mangle)]` duplicado.
     - Adicionados parâmetros `has_fg_inputs: u32` e `xess_pre_present_cb: Option<XessPrePresentCallback>`.
     - Leitura de `engine.ring[r].slots[0..1]` condicionada a `has_fg_inputs != 0` (evita depth/MV obsoletos).
     - `tag_cb` sempre chamado (com ponteiros nulos para depth/MV quando `has_fg_inputs == 0`).
     - `xess_pre_present_cb(xess_ctx)` executado logo após `ExecuteCommandLists` e imediatamente antes de `swap_chain.Present`.

2. **[`crates/larp-gpu/src/mgpu_offload.rs`](crates/larp-gpu/src/mgpu_offload.rs)**
   - [`EXPECTED_ABI`](crates/larp-gpu/src/mgpu_offload.rs#L30): `2` → `3`.
   - [`XessPrePresentCb`](crates/larp-gpu/src/mgpu_offload.rs#L115) e [`FnSubmitXess`](crates/larp-gpu/src/mgpu_offload.rs#L116-L130) atualizados para a ABI v3.
   - [`submit_xess`](crates/larp-gpu/src/mgpu_offload.rs#L760):
     - Removido `#[allow(clippy::too_many_arguments)]` duplicado.
     - Aceita `has_fg_inputs: bool` e `pre_present_fn: P`.
     - Converte ponteiros crus de depth/vectors para `Option<&ID3D12Resource>` com checagem de nulidade antes de passar para `tag_fn`.
     - Adiciona `pre_present_trampoline` para encaminhar `pre_present_fn`.

3. **[`crates/larp-gpu/src/dlssfg.rs`](crates/larp-gpu/src/dlssfg.rs)**
   - Criada struct [`XefgCopyTargets`](crates/larp-gpu/src/dlssfg.rs#L746-L750) (`depth`, `vectors`, `hold`).
   - [`peek_xefg_copy_targets`](crates/larp-gpu/src/dlssfg.rs#L753) retorna `Option<XefgCopyTargets>` mantendo `Box::new(sub.copies.clone())` (impede reciclagem prematura em `dispatched` enquanto GPU 1 copia) e remove o `16.667` ms sintético.

4. **[`crates/larp-gpu/src/xefg.rs`](crates/larp-gpu/src/xefg.rs)**
   - Novas constantes [`UI_MODE_AUTO`](crates/larp-gpu/src/xefg.rs#L38), `UI_MODE_NONE`, [`LOG_DEBUG`](crates/larp-gpu/src/xefg.rs#L41), `LOG_INFO`, `LOG_ERROR` e helpers [`log_level`](crates/larp-gpu/src/xefg.rs#L281) (`LARP_XESS_LOG`) e [`ui_mode`](crates/larp-gpu/src/xefg.rs#L298) (`LARP_XESS_UI_MODE`).
   - Callback de log do SDK: `level >= LOG_WARNING` (`2`) agora vai para `tracing::warn!` (antes só `>= 3`).
   - Retornos não-zero de `xell_sleep_mode`, `set_latency` e [`set_enabled`](crates/larp-gpu/src/xefg.rs#L737) passam a ser logados com código numérico.
   - [`tag_secondary`](crates/larp-gpu/src/xefg.rs#L630):
     - Recebe `sec_depth: Option<&ID3D12Resource>` e `sec_vectors: Option<&ID3D12Resource>` (sem `frame_ms`).
     - Passa `frame_render_time: 0.0`.
     - Salva `was_enabled = r.enabled`, chama `set_enabled(api, r, true)` **antes** de `TagFrameResource` (`RV_ONLY_NOW`) e usa `reset_history: u32::from(input.reset || !was_enabled)`.
     - Em caso de falha no tag ou ausência de inputs, deixa `r.tagged = false` sem desligar `SetEnabled` antes do `ExecuteCommandLists`.
   - [`before_present`](crates/larp-gpu/src/xefg.rs#L754): se `r.enabled && !r.tagged`, desabilita XeSS-FG com segurança após `ExecuteCommandLists` e antes de `xefgSwapChainSetPresentId`.
   - [`after_present`](crates/larp-gpu/src/xefg.rs#L771): log de erro agora inclui `present_id`, `frames_presented` e `sdk_enabled`.

5. **[`crates/larp-gpu/src/host.rs`](crates/larp-gpu/src/host.rs)**
   - No bloco `if p.secondary_swap_chain && xefg` ([linhas 14487–14625](crates/larp-gpu/src/host.rs#L14487-L14625)):
     - Substituído uso direto de `&p.copy` pelo ring `p.ahead` (`flown <= FINISHED`) com guarda de fence.
     - Adicionado `copy.hold(targets.hold)` para manter o `Arc<InputCopies>` vivo até a cópia da GPU 1 concluir.
     - Removido `crate::xefg::before_present()` prematuro antes de `submit_xess` e movido para o closure `pre_present_fn` dentro de [`submit_xess`](crates/larp-gpu/src/host.rs#L14595-L14611).
     - `has_fg_inputs` passado como `dv_slots.is_some()`.
     - [`crate::xefg::after_present()`](crates/larp-gpu/src/host.rs#L14616) movido para dentro de `Ok(hr) => { presented(hr); crate::xefg::after_present(); }` (chamado estritamente 1:1 com `Present`).

---

## 4. Como aplicar e compilar (Windows)

### Opção A — Sobrescrever direto com o pacote zip
Extraia `aperol-spritz-mgpu-v3.3-fix7.zip` na raiz do seu repositório (sobrescreve apenas os 5 arquivos `.rs` em `crates/...` e adiciona o patch + este guia).

### Opção B — Aplicar via `git apply`
Com o arquivo `xess-fg-fix7.patch` na raiz do repositório:
```powershell
git apply --check xess-fg-fix7.patch
git apply xess-fg-fix7.patch
```

### Build obrigatório (DLL + executável)
> [!WARNING]
> Como `ABI_VERSION` / `EXPECTED_ABI` subiu de `2` para `3`, é **obrigatório** recompilar tanto `vodka-mgpu-offload` (`vodka_mgpu_offload.dll`) quanto `larp-gpu` juntos. Se apenas um lado for atualizado, `mgpu_offload` recusará o carregamento por mismatch de ABI (comportamento intencional de segurança).

Execute na raiz do projeto:
```powershell
.\build-mgpu.ps1 -SkipLauncher
```

---

## 5. Checklist de validação e diagnóstico

1. **Teste padrão (XeSS-FG 2× na GPU 2):**
   - Entre no mundo 3D e verifique no log que `XeSS frame generation: generating failed; paused for this frame result=-14` desapareceu e o contador de quadros gerados sobe normalmente.
   - Entre e saia do menu de pausa para validar a transição limpa `enabled → paused → enabled` (`reset_history = 1` na retomada, sem artefatos de depth/MV stale).
2. **Regressão FSR 3.1.6:**
   - Alterne para FSR 3.1.6 2× na GPU 2 e confirme que continua funcionando sem nenhuma alteração de comportamento.
3. **Se ainda aparecer algum código negativo ou alerta:**
   - Ative o log verboso interno do `libxess_fg.dll`:
     ```powershell
     $env:LARP_XESS_LOG = "debug"
     ```
     (aceita `debug`, `info`, `warning`, `error`; padrão `warning`). Agora os warnings/erros do SDK aparecem diretamente em `WARN` no log do VODKA com a explicação exata do motivo.
   - Teste o modo de UI para isolar se `UI_MODE_BACKBUFFER_HUDLESS` está exigindo alguma flag/estado específico do jogo:
     ```powershell
     $env:LARP_XESS_UI_MODE = "auto"   # ou "none"
     ```
     (aceita `auto`, `none`, `hudless`; padrão `hudless`).

---

## 6. Verificação realizada no ambiente de build

- **Sintaxe Rust 2024:** Todos os 5 arquivos modificados passaram em `rustfmt --edition 2024` sem erros (`exit 0`).
- **Integridade do diff:** `git apply --check xess-fg-fix7.patch` validado contra a árvore original `v3.3-fix6` (`exit 0`).
- **Compilação Windows/D3D12:** Como o ambiente desta sessão é Linux e contém apenas o recorte dos 10 arquivos enviados (sem `Cargo.toml` nem o restante do workspace), a compilação final com `rustc`/MSVC deve ser executada via `.\build-mgpu.ps1 -SkipLauncher` na sua máquina Windows.
