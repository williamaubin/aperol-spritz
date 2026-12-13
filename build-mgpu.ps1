<#
.SYNOPSIS
Compila o frontend do Aperol Spritz MultiGPU, roda os testes unitarios, compila a DLL vodka_mgpu_offload.dll,
o vodka.exe e o Aperol Spritz.exe, e monta a pasta de teste isolada (dist-mgpu-test).

.PARAMETER CopyRuntimesFrom
Caminho opcional da sua pasta atual do VODKA (onde estao shader-replace\, fsr\, dlss\, etc.)
para copiar automaticamente para a pasta de teste.

.PARAMETER SkipLauncher
Pula a compilacao do launcher Tauri (util se voce so quiser recompilar a DLL e o vodka.exe).
#>
[CmdletBinding()]
param(
    [string]$CopyRuntimesFrom = "",
    [switch]$SkipLauncher
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location -LiteralPath $RepoRoot

function Require-Tool([string]$Name, [string]$Hint) {
    if (-not (Get-Command $Name -ErrorAction SilentlyContinue)) {
        throw "Ferramenta obrigatoria nao encontrada: '$Name'. $Hint"
    }
}

Write-Host "=== [1/7] Verificando ferramentas ===" -ForegroundColor Cyan
Require-Tool "cargo" "Instale o Rust (https://rustup.rs) com MSVC Build Tools."
if (-not $SkipLauncher) {
    Require-Tool "pnpm" "Instale Node.js + pnpm (npm install -g pnpm)."
}

if (-not $SkipLauncher) {
    Write-Host "`n=== [2/7] Gerando frontend do launcher Aperol Spritz (launcher\dist) ===" -ForegroundColor Cyan
    Push-Location (Join-Path $RepoRoot "launcher")
    try {
        if (Test-Path -LiteralPath "src\assets.d.ts") {
            Remove-Item -LiteralPath "src\assets.d.ts" -Force
        }
        if (-not (Test-Path -LiteralPath "node_modules")) {
            & pnpm install --frozen-lockfile
            if ($LASTEXITCODE -ne 0) {
                Write-Warning "pnpm --frozen-lockfile falhou; tentando pnpm install padrao..."
                & pnpm install
                if ($LASTEXITCODE -ne 0) { throw "pnpm install falhou." }
            }
        } else {
            Write-Host "  node_modules ja presente; pulando pnpm install." -ForegroundColor DarkGray
        }
        & pnpm build
        if ($LASTEXITCODE -ne 0) { throw "pnpm build falhou em launcher\." }
    } finally {
        Pop-Location
    }
} else {
    Write-Host "`n=== [2/7] Pulando frontend do launcher (-SkipLauncher) ===" -ForegroundColor Yellow
}

if (-not $SkipLauncher) {
    Write-Host "`n=== [3/7] Rodando testes unitarios do launcher ===" -ForegroundColor Cyan
    Push-Location (Join-Path $RepoRoot "launcher\src-tauri")
    try {
        & cargo test
        if ($LASTEXITCODE -ne 0) { throw "cargo test falhou em launcher\src-tauri." }
    } finally {
        Pop-Location
    }
} else {
    Write-Host "`n=== [3/7] Pulando testes do launcher (-SkipLauncher) ===" -ForegroundColor Yellow
}

Write-Host "`n=== [4/7] Compilando DLL vodka_mgpu_offload.dll (release) ===" -ForegroundColor Cyan
& cargo build --release -p vodka-mgpu-offload
if ($LASTEXITCODE -ne 0) { throw "Falha ao compilar vodka-mgpu-offload." }

Write-Host "`n=== [5/7] Compilando vodka.exe (release) ===" -ForegroundColor Cyan
& cargo build --release -p larp
if ($LASTEXITCODE -ne 0) { throw "Falha ao compilar larp (vodka.exe)." }

if (-not $SkipLauncher) {
    Write-Host "`n=== [6/7] Compilando Aperol Spritz.exe (Tauri release) ===" -ForegroundColor Cyan
    Push-Location (Join-Path $RepoRoot "launcher")
    try {
        & pnpm tauri build --no-bundle
        if ($LASTEXITCODE -ne 0) { throw "pnpm tauri build falhou." }
    } finally {
        Pop-Location
    }
} else {
    Write-Host "`n=== [6/7] Pulando build do launcher (-SkipLauncher) ===" -ForegroundColor Yellow
}

Write-Host "`n=== [7/7] Montando pasta de teste isolada: dist-mgpu-test ===" -ForegroundColor Cyan
$Dist = Join-Path $RepoRoot "dist-mgpu-test"
New-Item -ItemType Directory -Force -Path $Dist | Out-Null

$DllPath = Join-Path $RepoRoot "target\release\vodka_mgpu_offload.dll"
$ExeCandidates = @(
    (Join-Path $RepoRoot "target\release\vodka.exe"),
    (Join-Path $RepoRoot "target\release\larp.exe")
)
$CoreExe = $ExeCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (-not (Test-Path -LiteralPath $DllPath)) { throw "DLL nao encontrada em $DllPath" }
if (-not $CoreExe) { throw "Executavel principal nao encontrado em target\release\" }

Copy-Item -LiteralPath $DllPath -Destination (Join-Path $Dist "vodka_mgpu_offload.dll") -Force
Copy-Item -LiteralPath $CoreExe -Destination (Join-Path $Dist "vodka.exe") -Force

if (-not $SkipLauncher) {
    $LauncherCandidates = @(
        (Join-Path $RepoRoot "launcher\src-tauri\target\release\Aperol Spritz.exe"),
        (Join-Path $RepoRoot "launcher\src-tauri\target\release\larp-launcher.exe"),
        (Join-Path $RepoRoot "launcher\src-tauri\target\release\vodka-launcher.exe")
    )
    $LauncherExe = $LauncherCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if ($LauncherExe) {
        Copy-Item -LiteralPath $LauncherExe -Destination (Join-Path $Dist "Aperol Spritz.exe") -Force
    }
}

if ($CopyRuntimesFrom -and (Test-Path -LiteralPath $CopyRuntimesFrom)) {
    foreach ($Folder in @("shader-replace", "fsr", "dlss", "dlss-int8", "xess", "streamline", "mfg", "D3D12")) {
        $Src = Join-Path $CopyRuntimesFrom $Folder
        if (Test-Path -LiteralPath $Src) {
            Write-Host "  Copiando $Folder..."
            Copy-Item -LiteralPath $Src -Destination (Join-Path $Dist $Folder) -Recurse -Force
        }
    }
    foreach ($File in @("SDL3.dll")) {
        $SrcFile = Join-Path $CopyRuntimesFrom $File
        if (Test-Path -LiteralPath $SrcFile) {
            Write-Host "  Copiando $File..."
            Copy-Item -LiteralPath $SrcFile -Destination (Join-Path $Dist $File) -Force
        }
    }
}

Write-Host "`n=== Concluido com sucesso! ===" -ForegroundColor Green
Write-Host "Arquivos prontos em: $Dist"
Write-Host "  - vodka.exe"
Write-Host "  - vodka_mgpu_offload.dll"
if (-not $SkipLauncher) { Write-Host "  - Aperol Spritz.exe" }
