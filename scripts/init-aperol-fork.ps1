<#
.SYNOPSIS
Inicializa o repositorio Git do fork CaipiVodka MultiGPU a partir do repositorio
oficial do VODKA (upstream) e importa todas as suas modificacoes locais da v3.9.

.DESCRIPTION
Cria uma estrutura limpa com duas branches principais:
  - upstream-main : espelho 100% puro do repositorio oficial do criador (nunca editar)
  - caipi-mgpu   : seu fork CaipiVodka MultiGPU baseado na versao exata do criador

Tambem bloqueia push acidental para o remote 'upstream' (pushurl = DISABLED) e configura
o remote 'origin' apontando para o seu proprio repositorio no GitHub.

.PARAMETER UpstreamUrl
URL do repositorio Git oficial do criador do VODKA (ex: https://github.com/autor/vodka.git).

.PARAMETER OriginUrl
URL do seu repositorio/fork no GitHub (ex: https://github.com/seu-usuario/caipi-vodka.git).
Opcional: se nao informado, voce pode configurar depois com 'git remote add origin <URL>'.

.PARAMETER TargetDir
Pasta nova onde o repositorio Git do fork sera criado.
Padrao: C:\Users\Casa\Desktop\Gemini Recomp\Aperol-Spritz

.PARAMETER AperolSourceDir
Pasta atual do seu projeto ja modificado (ex: C:\Users\Casa\Desktop\Gemini Recomp\vodka-0.5.4).
O script copia apenas o codigo-fonte (ignorando target/, node_modules/, dist-mgpu-test/, DLLs, etc.).

.PARAMETER BaseRef
Tag, branch ou commit hash exato da versao do VODKA na qual o Aperol Spritz foi baseado
(ex: v0.5.4 ou um commit hash). Se omitido, tenta detectar uma tag contendo '0.5.4'; se nao
encontrar, usa o HEAD atual do upstream.

.PARAMETER UpstreamBranch
Nome da branch principal do upstream (ex: main ou master). Se omitido, detecta automaticamente.

.PARAMETER AperolBranch
Nome da branch do seu fork. Padrao: caipi-mgpu

.PARAMETER ListRefs
Apenas lista tags e ultimos commits do UpstreamUrl sem criar nada (util para escolher -BaseRef).

.PARAMETER SkipCommit
Importa os arquivos para a branch caipi-mgpu mas nao faz o commit inicial automaticamente.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$UpstreamUrl,

    [string]$OriginUrl = "https://github.com/williamaubin/caipi-vodka.git",

    [string]$TargetDir = "C:\Users\Casa\Desktop\Gemini Recomp\Aperol-Spritz",

    [string]$AperolSourceDir = "",

    [string]$BaseRef = "",

    [string]$UpstreamBranch = "",

    [string]$AperolBranch = "caipi-mgpu",

    [switch]$ListRefs,

    [switch]$SkipCommit
)

$ErrorActionPreference = "Stop"

function Require-Tool([string]$Name, [string]$Hint) {
    if (-not (Get-Command $Name -ErrorAction SilentlyContinue)) {
        throw "Ferramenta obrigatoria nao encontrada: '$Name'. $Hint"
    }
}

function Invoke-Git {
    param(
        [Parameter(ValueFromRemainingArguments = $true)]
        [string[]]$GitArgs
    )
    & git @GitArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Comando git falhou (exit $LASTEXITCODE): git $($GitArgs -join ' ')"
    }
}

Require-Tool "git" "Instale o Git for Windows (https://git-scm.com/download/win)."

if ($ListRefs) {
    Write-Host "=== Consultando branches e tags de $UpstreamUrl ===" -ForegroundColor Cyan
    & git ls-remote --heads --tags $UpstreamUrl
    if ($LASTEXITCODE -ne 0) {
        throw "Falha ao consultar '$UpstreamUrl'."
    }
    Write-Host "`nUse uma tag (ex: v0.5.4) ou branch no parametro -BaseRef." -ForegroundColor Yellow
    return
}

if (Test-Path -LiteralPath $TargetDir) {
    $existingItems = Get-ChildItem -LiteralPath $TargetDir -Force -ErrorAction SilentlyContinue
    if ($existingItems -and $existingItems.Count -gt 0) {
        throw "A pasta destino '$TargetDir' ja existe e nao esta vazia. Escolha uma pasta nova ou remova a pasta vazia."
    }
}

$KitDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$KitRoot = Split-Path -Parent $KitDir

Write-Host "=== [1/6] Clonando repositorio oficial (upstream) ===" -ForegroundColor Cyan
Write-Host "  Upstream : $UpstreamUrl"
Write-Host "  Destino  : $TargetDir"
Invoke-Git clone --origin upstream $UpstreamUrl $TargetDir

Push-Location -LiteralPath $TargetDir
try {
    # Bloqueia push acidental no repositorio do criador
    Invoke-Git remote set-url --push upstream DISABLED

    if ([string]::IsNullOrWhiteSpace($UpstreamBranch)) {
        $symRef = (& git symbolic-ref refs/remotes/upstream/HEAD 2>$null)
        if ($LASTEXITCODE -eq 0 -and $symRef) {
            $UpstreamBranch = ($symRef.Trim() -replace '^refs/remotes/upstream/', '')
        } else {
            $UpstreamBranch = (& git rev-parse --abbrev-ref HEAD).Trim()
        }
    }
    Write-Host "  Branch padrao do upstream: $UpstreamBranch" -ForegroundColor Gray

    if (-not [string]::IsNullOrWhiteSpace($OriginUrl)) {
        Write-Host "`n=== [2/6] Configurando seu repositorio GitHub (origin) ===" -ForegroundColor Cyan
        Invoke-Git remote add origin $OriginUrl
        Write-Host "  origin -> $OriginUrl" -ForegroundColor Gray
    } else {
        Write-Host "`n=== [2/6] Remote 'origin' nao informado (modo local por enquanto) ===" -ForegroundColor Yellow
        Write-Host "  Depois rode: git remote add origin https://github.com/SEU-USUARIO/SEU-REPO.git" -ForegroundColor Gray
    }

    # Cria branch espelho local 'upstream-main' rastreando upstream/<UpstreamBranch>
    Write-Host "`n=== [3/6] Preparando branch espelho 'upstream-main' e base do fork ===" -ForegroundColor Cyan
    Invoke-Git checkout -B upstream-main "upstream/$UpstreamBranch"

    # Descobre o commit base exato para o Aperol Spritz
    $resolvedBase = $BaseRef
    if ([string]::IsNullOrWhiteSpace($resolvedBase)) {
        $autoTag = (& git tag -l "*0.5.4*" | Select-Object -First 1)
        if ($autoTag) {
            $resolvedBase = $autoTag.Trim()
            Write-Host "  Tag base detectada automaticamente: $resolvedBase" -ForegroundColor Green
        } else {
            $resolvedBase = "upstream/$UpstreamBranch"
            Write-Host "  AVISO: Nenhuma tag '*0.5.4*' encontrada; usando '$resolvedBase' como base." -ForegroundColor Yellow
            Write-Host "  Se o criador ja avancou alem da 0.5.4, passe -BaseRef <commit-ou-tag-da-0.5.4>!" -ForegroundColor Yellow
        }
    } else {
        Write-Host "  Usando BaseRef informado: $resolvedBase" -ForegroundColor Green
    }

    $baseSha = (& git rev-parse --verify "$resolvedBase^{commit}").Trim()
    if ($LASTEXITCODE -ne 0) {
        throw "BaseRef '$resolvedBase' nao encontrado no repositorio upstream."
    }
    Write-Host "  Commit base resolvido: $baseSha" -ForegroundColor Gray

    # Cria a branch do fork a partir do commit base
    Invoke-Git checkout -B $AperolBranch $baseSha

    Write-Host "`n=== [4/6] Importando arquivos do CaipiVodka MultiGPU ===" -ForegroundColor Cyan
    if (-not [string]::IsNullOrWhiteSpace($AperolSourceDir)) {
        if (-not (Test-Path -LiteralPath $AperolSourceDir)) {
            throw "AperolSourceDir nao encontrado: $AperolSourceDir"
        }
        Write-Host "  Copiando codigo-fonte de: $AperolSourceDir" -ForegroundColor Gray

        $excludeDirs = @(
            ".git", "target", "node_modules", "dist", "dist-mgpu-test",
            "sync-reports", "shader-replace", "dlss", "dlss-int8", "fsr", "xess",
            ".vscode", ".idea", "logs", "cache", "tmp"
        )
        $excludeFiles = @(
            "*.exe", "*.dll", "*.pdb", "*.lib", "*.exp", "*.obj",
            "*.zip", "*.7z", "*.rar", "*.log", "*.dmp", "*.dxil", "*.cso",
            "mgpu-v3.4-bloco-a.patch"
        )

        $roboArgs = @(
            $AperolSourceDir,
            $TargetDir,
            "/E",
            "/R:1",
            "/W:1",
            "/NFL", "/NDL", "/NJH", "/NJS", "/NP",
            "/XD"
        ) + $excludeDirs + @("/XF") + $excludeFiles

        & robocopy @roboArgs | Out-Null
        if ($LASTEXITCODE -ge 8) {
            throw "robocopy falhou com codigo $LASTEXITCODE ao copiar '$AperolSourceDir'."
        }
        Write-Host "  Codigo-fonte importado com sucesso." -ForegroundColor Green
    } else {
        Write-Host "  AperolSourceDir nao informado; voce pode extrair seu zip v3.9 em '$TargetDir' agora." -ForegroundColor Yellow
    }

    # Copia os proprios scripts do kit (init-aperol-fork.ps1, sync-upstream.ps1, FORK-WORKFLOW.md)
    $targetScriptsDir = Join-Path $TargetDir "scripts"
    New-Item -ItemType Directory -Force -Path $targetScriptsDir | Out-Null
    foreach ($scriptName in @("init-aperol-fork.ps1", "sync-upstream.ps1")) {
        $srcScript = Join-Path $KitDir $scriptName
        if (Test-Path -LiteralPath $srcScript) {
            Copy-Item -LiteralPath $srcScript -Destination (Join-Path $targetScriptsDir $scriptName) -Force
        }
    }
    $srcGuide = Join-Path $KitRoot "FORK-WORKFLOW.md"
    if (Test-Path -LiteralPath $srcGuide) {
        Copy-Item -LiteralPath $srcGuide -Destination (Join-Path $TargetDir "FORK-WORKFLOW.md") -Force
    }

    # Atualiza .gitignore com artefatos especificos do Aperol Spritz (sem duplicar)
    Write-Host "`n=== [5/6] Atualizando .gitignore do Aperol Spritz ===" -ForegroundColor Cyan
    $gitignorePath = Join-Path $TargetDir ".gitignore"
    $existingIgnore = ""
    if (Test-Path -LiteralPath $gitignorePath) {
        $existingIgnore = Get-Content -LiteralPath $gitignorePath -Raw
    }
    $marker = "# --- CaipiVodka MultiGPU ---"
    if ($existingIgnore -notmatch [regex]::Escape($marker)) {
        $extraIgnore = @"

$marker
dist-mgpu-test/
sync-reports/
caipivodka-*.zip
*.log
"@
        Add-Content -LiteralPath $gitignorePath -Value $extraIgnore -Encoding UTF8
        Write-Host "  Regras do Aperol Spritz adicionadas ao .gitignore." -ForegroundColor Green
    }

    Write-Host "`n=== [6/6] Resumo das mudancas do Aperol Spritz vs upstream ($resolvedBase) ===" -ForegroundColor Cyan
    & git status --short

    if (-not $SkipCommit) {
        $porcelain = (& git status --porcelain)
        if ($porcelain) {
            Invoke-Git add -A
            Invoke-Git commit -m "feat(aperol): CaipiVodka MultiGPU v3.9 baseline"
            Write-Host "`nCommit inicial criado na branch '$AperolBranch'!" -ForegroundColor Green
        } else {
            Write-Host "`nNenhuma alteracao pendente para commitar." -ForegroundColor Yellow
        }
    } else {
        Write-Host "`n-SkipCommit ativo: revise com 'git status' e 'git diff --stat' antes de commitar." -ForegroundColor Yellow
    }

    Write-Host "`n================================================================" -ForegroundColor Green
    Write-Host "Fork Aperol Spritz inicializado em: $TargetDir" -ForegroundColor Green
    Write-Host "================================================================" -ForegroundColor Green
    Write-Host "Proximos passos:" -ForegroundColor Cyan
    Write-Host "  1. Entre na pasta:   cd `"$TargetDir`""
    if (-not [string]::IsNullOrWhiteSpace($OriginUrl)) {
        Write-Host "  2. Suba pro GitHub:  git push -u origin upstream-main"
        Write-Host "                       git push -u origin $AperolBranch"
    } else {
        Write-Host "  2. Crie um repo no GitHub e rode:"
        Write-Host "                       git remote add origin https://github.com/SEU-USUARIO/caipi-vodka.git"
        Write-Host "                       git push -u origin upstream-main"
        Write-Host "                       git push -u origin $AperolBranch"
    }
    Write-Host "  3. Para ver novidades do criador a qualquer momento:"
    Write-Host "                       powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode inspect"
}
finally {
    Pop-Location
}
