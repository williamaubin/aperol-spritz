# Atualização do repositório para CaipiVodka — passo a passo

Este pacote contém as alterações de código e marca para o projeto **CaipiVodka MultiGPU**. Ele não substitui sua pasta local de compilação nem contém uma pasta `.git`.

## 1. Faça uma cópia de segurança

Feche o launcher e o jogo. Na sua pasta de projeto atual, confira se não há alterações locais importantes:

```powershell
git status --short
```

Se houver arquivos modificados que você deseja preservar, faça uma cópia da pasta antes de continuar.

## 2. Copie os arquivos para a pasta que você já usa

1. Extraia o ZIP de atualização.
2. Abra a pasta extraída `caipi-vodka-caipi-mgpu`.
3. Copie **todo o conteúdo** dela para a raiz da pasta de projeto que você já usa para compilar.
4. Quando o Windows perguntar, escolha **Substituir os arquivos no destino**.
5. **Não apague a pasta `.git`**, `target`, `dist-mgpu-test`, pastas de runtimes ou dados locais.

O diretório de compilação continua sendo o mesmo. O novo script `build-mgpu.ps1` apenas passará a gerar `CaipiVodka.exe` e os dois arquivos de atualização.

## 3. Confira o GitHub e a branch

Abra o PowerShell na raiz do projeto e rode:

```powershell
git remote -v
git branch --show-current
```

O `origin` deve apontar para `https://github.com/williamaubin/caipi-vodka.git` e a branch deve ser `caipi-mgpu`. Se o `origin` ainda apontar para o repositório antigo, altere apenas o endereço:

```powershell
git remote set-url origin https://github.com/williamaubin/caipi-vodka.git
git fetch origin
```

Agora entre na branch nova. Se ela já existir localmente:

```powershell
git switch caipi-mgpu
```

Se o Git disser que ela só existe no servidor, crie a cópia local acompanhando a branch remota:

```powershell
git switch --track -c caipi-mgpu origin/caipi-mgpu
```

Confira novamente:

```powershell
git branch --show-current
git status --short
```

O primeiro comando deve mostrar `caipi-mgpu`. Não use `git push --force`, não apague tags antigas e não continue se o Git indicar conflitos ou alterações locais que você não reconhece.

## 4. Compile e teste no seu PC Windows

```powershell
powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1
```

Ao terminar, confira a pasta `dist-mgpu-test`. Ela deve conter:

- `CaipiVodka.exe`
- `vodka.exe`
- `vodka_mgpu_offload.dll`
- `vodka-win64.zip`
- `SHA256SUMS.txt`

Teste o launcher e o jogo antes de publicar. Os runtimes DLSS/FSR/XeSS que você já mantinha podem continuar na pasta de teste; o ZIP de auto-update não os inclui.

## 5. Publique no GitHub

O README contém os detalhes técnicos. As notas da primeira release estão em `RELEASE-NOTES-v4.2.2.md`.

Depois dos testes, você pode usar o script de publicação, que confere o repositório, a branch, os arquivos do build e impede sobrescrever uma tag já existente:

```powershell
powershell -ExecutionPolicy Bypass -File .\publish-caipivodka-release.ps1 -Version 4.2.2
```

Leia as confirmações mostradas pelo script. Para continuar, digite `PUBLICAR` quando solicitado.

Se o GitHub CLI (`gh`) estiver instalado, a Release será criada com os dois assets. Sem `gh`, o script abrirá a página de nova Release, copiará as notas e mostrará quais dois arquivos anexar.

**Atenção:** a versão `v4.2.2` só pode ser publicada se essa tag ainda não existir em `caipi-vodka`. Se ela já existir, não force nem substitua a tag; escolha uma nova versão e atualize as versões do launcher antes de compilar.
