# CaipiVodka MultiGPU — guia do fork e sincronização

Este repositório é o fork **CaipiVodka MultiGPU** do projeto VODKA. O código de renderização e o núcleo MultiGPU continuam baseados no upstream; as alterações deste fork ficam na branch `caipi-mgpu`.

- **Repositório do fork:** https://github.com/williamaubin/caipi-vodka
- **Branch do fork:** `caipi-mgpu`
- **Upstream técnico:** https://github.com/skuza-oss/vodka
- **Diretório local de compilação:** continue usando a pasta de trabalho que já existe no seu PC.

## 1. Conferir os remotes e a branch

Dentro da pasta do projeto:

```powershell
git remote -v
git branch --show-current
```

O remote `origin` deve apontar para `https://github.com/williamaubin/caipi-vodka.git`, e a branch atual deve ser `caipi-mgpu`. O upstream oficial pode continuar cadastrado separadamente como `upstream` para buscar atualizações técnicas; ele **não** é usado pelo auto-updater do launcher.

## 2. Compilar no Windows

Na raiz do repositório, execute:

```powershell
powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1
```

Opcionalmente, copie runtimes já existentes para a pasta de teste:

```powershell
powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1 -CopyRuntimesFrom "C:\caminho\da\instalacao-atual"
```

O build prepara `dist-mgpu-test` com `vodka.exe`, `vodka_mgpu_offload.dll` e `CaipiVodka.exe`. Também cria `vodka-win64.zip` e `SHA256SUMS.txt`, que são os dois arquivos obrigatórios do auto-updater.

## 3. Sincronizar com o VODKA upstream com cuidado

O script de sincronização mantém a branch `caipi-mgpu` intacta enquanto prepara uma branch temporária. Primeiro faça apenas a inspeção:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode inspect
```

Se decidir incorporar atualizações, prepare a branch temporária:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode apply
```

Compile e teste a branch temporária antes de promovê-la:

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode promote
```

O parâmetro histórico `-AperolBranch` continua aceito por compatibilidade com scripts antigos; seu valor padrão agora é `caipi-mgpu`.

## 4. Publicar uma versão

Depois de compilar e testar, use:

```powershell
powershell -ExecutionPolicy Bypass -File .\publish-caipivodka-release.ps1 -Version 4.2.2
```

O script confere o repositório e a branch, cria o commit, envia a branch e a tag `v4.2.2` sem force-push e publica o ZIP e o checksum na Release do GitHub.

> **Importante:** o auto-updater do CaipiVodka consulta apenas `williamaubin/caipi-vodka`. Para uma versão aparecer como atualização, publique a Release nesse repositório com os assets chamados exatamente `vodka-win64.zip` e `SHA256SUMS.txt`.
