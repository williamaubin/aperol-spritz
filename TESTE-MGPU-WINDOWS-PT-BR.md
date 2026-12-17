# CaipiVodka MultiGPU — pacote candidato para teste no Windows

Este pacote reúne a integração do upstream VODKA v0.7.6 com as alterações MultiGPU do CaipiVodka 4.2.2. **É um pacote-fonte para compilação e teste, não um instalador nem um binário já validado.**

## Segurança da instalação

- Extraia o ZIP em uma pasta nova, separada da instalação atual do CaipiVodka/VODKA.
- Não copie os arquivos por cima da instalação estável e não use o atualizador para instalar este candidato.
- A branch/tag estável `caipi-mgpu` / `v4.2.2` não faz parte deste pacote e não é modificada por ele.
- O pacote não contém executáveis compilados, DLLs de runtime nem bibliotecas de terceiros que devam ser obtidas separadamente.

## Compilação

Requisitos no Windows: Rust com toolchain MSVC, Visual Studio Build Tools com C++/Windows SDK, Node.js 22 ou superior e pnpm.

Abra PowerShell na pasta extraída e execute:

```powershell
Set-ExecutionPolicy -Scope Process Bypass
.\build-mgpu.ps1 *>&1 | Tee-Object .\build-mgpu-test.log
```

O script instala as dependências do launcher somente quando as ferramentas locais estão ausentes, sempre usando `pnpm install --frozen-lockfile`. Em seguida, compila os testes do launcher, a DLL `vodka_mgpu_offload.dll`, o núcleo `vodka.exe` e o launcher `CaipiVodka.exe`. Os arquivos de teste ficam em `dist-mgpu-test`.

A cópia de runtimes existentes (por exemplo, DLSS/FSR/XeSS e `shader-replace`) é opcional. Para compilar sem essa cópia, use o comando acima sem parâmetros extras. Se quiser copiar os runtimes da instalação anterior, informe o caminho real da pasta — não use literalmente um caminho de exemplo:

```powershell
.\build-mgpu.ps1 -CopyRuntimesFrom "C:\PASTA\REAL\DA\INSTALACAO" *>&1 | Tee-Object .\build-mgpu-test.log
```

O script valida esse caminho antes de iniciar a compilação, lê a pasta de origem e copia os runtimes selecionados para `dist-mgpu-test`; não altera a instalação de origem.

## Teste funcional MultiGPU

1. Execute `dist-mgpu-test\CaipiVodka.exe` a partir da pasta de teste.
2. Aponte o launcher para o jogo e os diretórios necessários, sem reutilizar uma pasta de dados que não tenha backup.
3. Em configurações de inicialização, confirme que `Multi-GPU Offload` está inicialmente em `Off (Single GPU)`. Primeiro valide que o jogo inicia nesse modo.
4. Selecione o modo MultiGPU desejado e a GPU secundária. Faça os primeiros testes com resolução nativa/mesma resolução e sem habilitar opções extras de latência.
5. Verifique imagem, estabilidade, apresentação na tela ligada à GPU 2, uso de VRAM e overlay de desempenho. Depois teste separadamente upscaling, frame generation e frame warp.
6. Para regressão, volte `Multi-GPU Offload` para `Off (Single GPU)` e confirme que o caminho de GPU única continua funcionando.

Não considere o teste concluído somente porque o launcher abriu. O ponto crítico é verificar a compilação Windows real e o runtime D3D12 em uma máquina com duas GPUs físicas compatíveis.

## Correções desta revisão (candidato 3)

Os primeiros logs do Windows apontaram dois problemas de sintaxe no launcher. Eles foram corrigidos: a validação dos nomes do executável foi recolocada dentro da condição correta em `launcher/src-tauri/src/config.rs`, e o fechamento duplicado da função `definitions()` foi removido de `launcher/src-tauri/src/settings.rs`.

O log seguinte apontou uma inferência de tipo insuficiente na enumeração DXGI em `launcher/src-tauri/src/platform/windows/hardware.rs`. A lista de adaptadores agora declara explicitamente o tipo `Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)>`, eliminando a ambiguidade antes da primeira inserção. O `DXGI_ADAPTER_DESC1` é a estrutura retornada pelo método `IDXGIAdapter1::GetDesc1`.

O script `build-mgpu.ps1` também executa ferramentas nativas verificando o código de saída real, para não tratar mensagens normais de stderr do pnpm/Cargo como falhas por si só.

Este candidato deve ser extraído em uma pasta nova. Não misture arquivos da versão anterior com esta.

## O que já foi verificado antes de entregar

- Testes de frontend/launcher executados com Node.js 22: **204 passaram, 0 falharam**.
- Testes Python do repositório: **33 passaram, com 46 subtestes**.
- Verificação de consistência estática: ABI esperado pelo carregador = 6; a DLL implementa as 21 funções requeridas pelo carregador.
- `git diff --check` e a varredura de marcadores de conflito no conteúdo de trabalho passaram. O arquivo histórico `xess-fg-fix7.patch` contém linhas em branco com espaços finais, sem alterar o código-fonte executável.
- No Windows do usuário, o build de frontend Vite foi concluído; o `cargo test` avançou até a compilação do launcher e indicou a inferência de tipo agora corrigida nesta revisão.

## Limitações conhecidas desta entrega

Esta revisão ainda não tem confirmação de `cargo test` bem-sucedido nem build final Tauri/núcleo/DLL. Também não foram feitos testes runtime D3D12 com duas GPUs físicas neste ambiente. A próxima execução no Windows é necessária para encontrar eventuais erros subsequentes. Não publique nem distribua este candidato antes de concluir esses testes.

Ao reportar um erro, envie `build-mgpu-test.log`, a mensagem completa e, se o programa abrir, os logs gerados pelo próprio CaipiVodka. Não envie dumps ou arquivos pessoais do jogo sem revisar o conteúdo.
