# CaipiVodka v4.2.2 — registro das alterações

Este documento registra o escopo da conversão do fork. A regra aplicada foi **preservar o que já funcionava**: a lógica de renderização D3D12, os shaders, os algoritmos MultiGPU, a configuração técnica e o fluxo de jogo não foram refatorados nesta atualização.

## Identidade visual

- Aplicado o logo, ícone e favicon recebidos no pack de marca.
- Paleta do launcher atualizada para azul-marinho, verde e amarelo/dourado; o antigo tom laranja foi removido da paleta ativa.
- Nome visível atualizado para **CaipiVodka**.
- `productName` e título da janela atualizados.

## GitHub e atualizador

- Repositório de releases definido como `williamaubin/caipi-vodka`.
- Consulta de versões, histórico, download e rollback limitados ao GitHub do CaipiVodka.
- Removidos os fallbacks para o upstream VODKA e para o espelho de terceiros.
- Mantidos o SHA-256, validação de URL, allowlist de arquivos e instalador transacional.
- Atalho **GitHub CaipiVodka** direciona para o novo repositório.
- Ações Fluxer e Ko-fi removidas da interface e das traduções ativas.

## Compatibilidade preservada de propósito

- O identificador Tauri `app.skuza.vodka` foi mantido para não perder preferências e dados locais já gravados.
- O ID da paleta `ember` e o preset técnico correspondente foram mantidos para não invalidar a preferência de cor já salva; apenas as cores visíveis desse preset foram alteradas.
- Os nomes técnicos `vodka.exe` e `vodka_mgpu_offload.dll` foram mantidos, pois fazem parte dos contratos do runtime e do atualizador.
- O nome visível do executável do launcher passa a ser `CaipiVodka.exe`.
- Não foi feita alteração nos arquivos do núcleo em `crates/`, nos shaders ou no pipeline de renderização MultiGPU.

## Compilação e publicação

- Versão do launcher elevada para `4.2.2` para que instalações que já estejam em `4.2.1` reconheçam a nova release.
- `build-mgpu.ps1` prepara `dist-mgpu-test`, os três binários e o ZIP de atualização com checksum.
- `publish-caipivodka-release.ps1` confere repositório, branch, tag e assets antes de publicar; não usa force-push e não sobrescreve tags existentes.
- O passo a passo para Windows está em `ATUALIZACAO-CAIPIVODKA-PT-BR.md`.

## Validação realizada neste ambiente

- 23 arquivos TypeScript verificados por transpilação sintática: sem erros de sintaxe.
- Testes de frontend: 51 passaram e 1 teste de cobertura geral das traduções falhou. A mesma falha já existe no pacote original de entrada e não é introduzida por esta rebrand; não se trata de um erro de compilação.
- Não foi possível compilar os executáveis Windows neste ambiente, pois não há toolchain Rust/MSVC nem pnpm instalado. A compilação real deve ser feita no PC Windows pelo script `build-mgpu.ps1`.
