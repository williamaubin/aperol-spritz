# Aperol Spritz MultiGPU — Guia de Fork e Sincronização com o VODKA (Upstream)

Este kit mantém seu fork **Aperol Spritz MultiGPU** 100% organizado em Git + GitHub, permitindo:
1. **Acompanhar tudo que o criador do VODKA mudou** (commits + arquivos + previsão de conflito **antes** de mexer no seu código).
2. **Aplicar atualizações do criador sem risco** em uma branch temporária `sync/upstream-...`, preservando sempre sua branch principal intacta.
3. **Resolver conflitos em minutos** (manualmente no VS Code ou enviando o `conflicts-*.zip` gerado automaticamente para o Gemini resolver).
4. **Exportar um `.patch` limpo** contendo apenas o código do Aperol Spritz.

---

## Arquitetura das Branches

```mermaid
flowchart LR
    U["upstream (Repo Oficial do Criador)"] -->|git fetch| UM["upstream-main (Espelho 100% puro)"]
    UM -->|sync-upstream.ps1 -Mode apply| S["sync/upstream-DATA (Teste seguro)"]
    A["aperol-mgpu (Seu Fork Estavel)"] -->|base| S
    S -->|build OK -> promote| A
    A -->|git push origin| GH["origin (Seu GitHub)"]
    UM -->|git push origin| GH
```

- **`upstream-main`**: cópia 100% pura do repositório oficial do criador (nunca edite nada aqui).
- **`aperol-mgpu`**: sua branch do **Aperol Spritz MultiGPU** (todas as nossas alterações ficam aqui).
- **`sync/upstream-...`**: branch temporária criada toda vez que o criador lança atualizações — você compila e testa nela antes de promover para `aperol-mgpu`.

---

## Passo 1 — Setup Inicial (fazer 1 única vez)

### 1.1. Crie um repositório vazio no seu GitHub
No GitHub, crie um repositório novo (ex: `aperol-spritz`, **sem** README nem `.gitignore` inicial) e copie a URL dele, por exemplo:
`https://github.com/SEU-USUARIO/aperol-spritz.git`

### 1.2. Extraia o kit de sincronização
Extraia `aperol-spritz-git-kit.zip` em uma pasta temporária (ex: `C:\Users\Casa\Desktop\Gemini Recomp\git-kit`).

### 1.3. (Opcional) Veja as tags/versões do repositório oficial do criador
Para confirmar o nome exato da tag/commit da `0.5.4` no repo do criador:
```powershell
powershell -ExecutionPolicy Bypass -File "C:\Users\Casa\Desktop\Gemini Recomp\git-kit\scripts\init-aperol-fork.ps1" `
  -UpstreamUrl "https://github.com/AUTOR-DO-VODKA/vodka.git" `
  -ListRefs
```

### 1.4. Crie o repositório Git limpo do Aperol Spritz
Rode o comando abaixo substituindo as 2 URLs (e, se necessário, o `-BaseRef` com a tag ou commit exato da `0.5.4`):
```powershell
powershell -ExecutionPolicy Bypass -File "C:\Users\Casa\Desktop\Gemini Recomp\git-kit\scripts\init-aperol-fork.ps1" `
  -UpstreamUrl "https://github.com/AUTOR-DO-VODKA/vodka.git" `
  -OriginUrl "https://github.com/SEU-USUARIO/aperol-spritz.git" `
  -TargetDir "C:\Users\Casa\Desktop\Gemini Recomp\Aperol-Spritz" `
  -AperolSourceDir "C:\Users\Casa\Desktop\Gemini Recomp\vodka-0.5.4" `
  -BaseRef "v0.5.4"
```
> [!TIP]
> Se o criador não usar tag `v0.5.4`, passe no `-BaseRef` o **hash do commit** da `0.5.4` (os 7 primeiros caracteres já bastam). Se você omitir `-BaseRef`, o script tenta achar automaticamente uma tag `*0.5.4*`.

### 1.5. Suba o fork inicial para o seu GitHub
```powershell
cd "C:\Users\Casa\Desktop\Gemini Recomp\Aperol-Spritz"
git push -u origin upstream-main
git push -u origin aperol-mgpu
```
Pronto! A pasta `C:\Users\Casa\Desktop\Gemini Recomp\Aperol-Spritz` passa a ser o seu repositório oficial de desenvolvimento, e a `vodka-0.5.4` antiga pode ficar guardada apenas como backup (ou fonte para `-CopyRuntimesFrom` no `build-mgpu.ps1`).

---

## Passo 2 — Fluxo Diário (toda vez que o criador atualizar o VODKA)

Dentro de `C:\Users\Casa\Desktop\Gemini Recomp\Aperol-Spritz`:

### 2.1. Inspecionar o que o criador mudou (100% seguro, não altera nada)
```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode inspect
```
O script vai:
- Baixar todos os commits novos do criador (`git fetch upstream`).
- Salvar um relatório completo em `sync-reports\report-DATA.md`.
- Mostrar no terminal:
  - Quantos commits novos existem e o resumo de cada um.
  - Quais arquivos o criador editou que **também** são editados pelo Aperol Spritz.
  - Um **dry-run em memória** dizendo exatamente quais arquivos (se houver) terão **conflito real**!

### 2.2. Aplicar as atualizações do criador em uma branch de teste
```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode apply
```
*(Por padrão usa `-Strategy merge`, ideal para manter histórico limpo no GitHub sem `force-push`. Se preferir rebase linear, use `-Strategy rebase`.)*

- **Se der 0 conflitos:**
  1. Compile e teste o jogo:
     ```powershell
     powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1
     ```
  2. Funcionou 100%? Promova para `aperol-mgpu` e já suba pro seu GitHub:
     ```powershell
     powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode promote -Push
     ```

- **Se houver conflitos em algum arquivo:**
  - Sua branch `aperol-mgpu` continua **100% intacta**!
  - O script gera automaticamente o pacote `sync-reports\conflicts-DATA.zip` contendo:
    - `sync-report.md` (o que o criador mudou)
    - `conflicted/` (os arquivos com marcadores `<<<<<<<` / `>>>>>>>`)
    - `upstream-diff/` (o patch exato do que o criador mudou naquele arquivo)
    - `aperol-diff/` (o patch exato do que o Aperol Spritz mudou naquele arquivo)
  - Você pode:
    - **Opção A (VS Code):** abrir os arquivos listados, resolver os conflitos, rodar `git add -A`, `git commit`, testar com `.\build-mgpu.ps1`, e finalizar com `.\scripts\sync-upstream.ps1 -Mode promote -Push`.
    - **Opção B (Com o Gemini):** anexar o `sync-reports\conflicts-DATA.zip` aqui no chat — com os dois diffs lado a lado, resolvo todos os conflitos e te devolvo os arquivos prontos!
    - **Opção C (Abortar e tentar depois):**
      ```powershell
      git merge --abort
      git checkout aperol-mgpu
      ```

---

## Passo 3 — Exportar o Patch Limpo do Aperol Spritz (Opcional)

Para gerar um arquivo `.patch` unificado com **apenas** as modificações do Aperol Spritz em relação ao VODKA oficial:
```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode export-patch
```
Os arquivos são salvos em `sync-reports\aperol-spritz-*.patch` e `aperol-spritz-files-*.txt`.

---

## Boas Práticas para Ter Quase Zero Conflitos no Futuro

1. **Mantenha código novo em módulos próprios** (como já fazemos em `crates/vodka-mgpu-offload/` e `crates/larp-gpu/src/mgpu_offload.rs`), colocando apenas chamadas curtas de 1–5 linhas nos arquivos originais do criador.
2. **Nunca edite `upstream-main`** — trabalhe sempre em `aperol-mgpu` (ou branches de feature criadas a partir dela).
3. **Sincronize com frequência** (a cada versão ou a cada poucos dias): merges frequentes são quase sempre 100% automáticos; deixar acumular 200 commits aumenta muito a chance de conflito.
4. **Faça commits pequenos e descritivos** em `aperol-mgpu` (ex: `feat(mgpu): ...`, `perf(vram): ...`) — isso deixa o histórico do seu GitHub profissional e fácil de reverter qualquer experimento!
