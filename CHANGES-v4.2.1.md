# Aperol Spritz MultiGPU v4.2.1

Polimento direto sobre a **v4.2** (Base: **VODKA v0.7.0**).

## Novidades e Correções

1. **Nova Barra de Compilação de Shaders (`crates/larp-gpu/src/pipeline/make.rs`)**
   - Substitui o antigo contador `1000 / 1079` por um card compacto no topo central com **percentual com 1 casa decimal (`10.3% → 10.7%`)** e **barra de progresso laranja Ember (6 px)** renderizada na nova fonte TrueType (`Cascadia Mono`).
   - **Progresso monotônico suavizado (8 Hz):** nunca volta para trás quando novos shaders entram na fila e inclui avanço suave + pontos animados (`Compiling shaders...`) para nunca parecer travado durante compilações pesadas no driver.
   - Ao concluir, fecha em verde esmeralda (`Shaders ready · 100.0%`) e some automaticamente.

2. **Fix da métrica `t` (thread mais carregada da CPU) no F9 Pro HUD (`crates/larp-gpu/src/overlay/perf.rs`)**
   - Corrigido o offset de `UniqueProcessId` em `SYSTEM_PROCESS_INFORMATION` no Windows x64 (`0x50` em vez de `0x68`), restaurando a leitura real do `t XX%` na linha `CPU`.

3. **Ajuste fino da fonte TrueType (`crates/larp-gpu/src/overlay/font.rs`)**
   - Ajustada a altura *em-height* para `0.78×` com alinhamento exato na baseline `14/18`, garantindo respiro perfeito para letras com descendente (`g`, `p`, `q`, `y` — ex.: `+24 fg`, `fps`, `geometry`) sem cortar a base e sem chamada redundante a `GetTextMetricsW`.

4. **Launcher (`launcher/src/main.ts`)**
   - Badge de versão atualizado para **`v4.2.1`**.
