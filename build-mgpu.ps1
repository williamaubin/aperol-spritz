<#
.SYNOPSIS
Compila o CaipiVodka MultiGPU para Windows e prepara a pasta de teste e o ZIP
que o atualizador do CaipiVodka publica no GitHub.

.DESCRIPTION
Preserva os nomes tecnicos do nucleo VODKA e da DLL MultiGPU para manter a
compatibilidade com o codigo de runtime existente. O launcher novo sai como
CaipiVodka.exe. O mesmo VODKA_BUILD_ID e incorporado no core e no launcher.

.PARAMETER CopyRuntimesFrom
Caminho opcional de uma instalacao anterior para copiar as pastas de runtime
(shader-replace, fsr, dlss, xess, etc.) para dist-mgpu-test.

.PARAMETER SkipLauncher
Pula frontend e launcher. Nesse modo, nao e criado o ZIP do auto-updater,
pois ele exige o par core + launcher da mesma compilacao.
#>
[CmdletBinding()]
param(
    [string]$CopyRuntimesFrom = "",
    [switch]$SkipLauncher
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location -LiteralPath $RepoRoot

# Validate optional runtime source before starting a long build. The source ZIP
# is not a Git checkout, so .git metadata is intentionally not required.
if ($CopyRuntimesFrom -and -not (Test-Path -LiteralPath $CopyRuntimesFrom -PathType Container)) {
    throw "Pasta indicada em -CopyRuntimesFrom nao existe: $CopyRuntimesFrom. Informe a pasta real da instalacao anterior ou omita esse parametro."
}

function Require-Tool([string]$Name, [string]$Hint) {
    if (-not (Get-Command $Name -ErrorAction SilentlyContinue)) {
        throw "Ferramenta obrigatoria nao encontrada: '$Name'. $Hint"
    }
}

# Windows PowerShell 5.1 pode transformar mensagens enviadas por programas
# nativos ao stderr (por exemplo, a linha de comando exibida pelo pnpm) em
# NativeCommandError. Com ErrorActionPreference=Stop isso interrompe o script
# antes de conseguirmos ler o codigo de saida real. Execute ferramentas nativas
# com essa conversao desativada e valide explicitamente $LASTEXITCODE.
function Invoke-NativeCommand([string]$Command, [string[]]$Arguments, [string]$FailureMessage) {
    $PreviousErrorActionPreference = $ErrorActionPreference
    $HasNativePreference = $null -ne (Get-Variable -Name PSNativeCommandUseErrorActionPreference -ErrorAction SilentlyContinue)
    if ($HasNativePreference) {
        $PreviousNativePreference = $PSNativeCommandUseErrorActionPreference
    }
    try {
        $ErrorActionPreference = "Continue"
        if ($HasNativePreference) {
            $PSNativeCommandUseErrorActionPreference = $false
        }
        & $Command @Arguments
        $NativeExitCode = $LASTEXITCODE
    } finally {
        $ErrorActionPreference = $PreviousErrorActionPreference
        if ($HasNativePreference) {
            $PSNativeCommandUseErrorActionPreference = $PreviousNativePreference
        }
    }
    if ($NativeExitCode -ne 0) {
        throw "$FailureMessage Codigo de saida: $NativeExitCode."
    }
}

Write-Host "=== [1/7] Verificando ferramentas ===" -ForegroundColor Cyan
Require-Tool "cargo" "Instale Rust via https://rustup.rs e o MSVC Build Tools do Visual Studio."
if (-not $SkipLauncher) {
    Require-Tool "pnpm" "Instale Node.js 22+ e pnpm (npm install -g pnpm)."
}

# CaipiVodka fork customization: both executables need one identical build stamp
# for the updater's rollback-pair verification. A source ZIP has no .git folder;
# use a neutral fallback instead of invoking Git or failing the build.
$BuildCommit = "000000000000"
$GitMetadata = Join-Path $RepoRoot ".git"
if ((Test-Path -LiteralPath $GitMetadata) -and (Get-Command git -ErrorAction SilentlyContinue)) {
    try {
        $GitOutput = & git -C $RepoRoot rev-parse --short=12 HEAD 2>$null
        if ($LASTEXITCODE -eq 0 -and "$GitOutput".Trim() -match '^[0-9a-fA-F]{12}$') {
            $BuildCommit = "$GitOutput".Trim()
        }
    } catch {
        # Keep the fallback build ID when Git metadata is unavailable/unreadable.
    }
}
$BuildTime = (Get-Date).ToUniversalTime().ToString("yyyyMMddHHmmss")
$env:VODKA_BUILD_ID = "$($BuildCommit.ToLowerInvariant())-$BuildTime"
Write-Host "  Build ID: $env:VODKA_BUILD_ID" -ForegroundColor DarkGray

if (-not $SkipLauncher) {
    Write-Host "`n=== [2/7] Gerando frontend do CaipiVodka (launcher\dist) ===" -ForegroundColor Cyan
    Push-Location (Join-Path $RepoRoot "launcher")
    try {
        if (Test-Path -LiteralPath "src\assets.d.ts") {
            Remove-Item -LiteralPath "src\assets.d.ts" -Force
        }
        # An existing node_modules folder can be incomplete (for example, after
        # an interrupted install). Check the actual executables instead of only
        # checking whether the directory exists. The frozen lockfile remains
        # authoritative and is never rewritten by this script.
        $FrontendTools = @(
            (Join-Path $RepoRoot "launcher\node_modules\.bin\tsc.cmd"),
            (Join-Path $RepoRoot "launcher\node_modules\.bin\vite.cmd"),
            (Join-Path $RepoRoot "launcher\node_modules\.bin\tauri.cmd")
        )
        $MissingFrontendTools = @($FrontendTools | Where-Object { -not (Test-Path -LiteralPath $_ -PathType Leaf) })
        if ($MissingFrontendTools.Count -gt 0) {
            Write-Host "  Dependencias incompletas; instalando pelo pnpm-lock.yaml..." -ForegroundColor Yellow
            Invoke-NativeCommand "pnpm" @("install", "--frozen-lockfile") "pnpm install --frozen-lockfile falhou. O lockfile nao foi alterado; confira a versao do pnpm e tente novamente."
        } else {
            Write-Host "  Ferramentas do frontend encontradas; mantendo node_modules atual." -ForegroundColor DarkGray
        }
        foreach ($Tool in $FrontendTools) {
            if (-not (Test-Path -LiteralPath $Tool -PathType Leaf)) {
                throw "Ferramenta do frontend ausente apos a instalacao: $Tool"
            }
        }
        Invoke-NativeCommand "pnpm" @("build") "pnpm build falhou em launcher\."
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
        Invoke-NativeCommand "cargo" @("test") "cargo test falhou em launcher\src-tauri."
    } finally {
        Pop-Location
    }
} else {
    Write-Host "`n=== [3/7] Pulando testes do launcher (-SkipLauncher) ===" -ForegroundColor Yellow
}

Write-Host "`n=== [4/7] Compilando DLL vodka_mgpu_offload.dll (release) ===" -ForegroundColor Cyan
Invoke-NativeCommand "cargo" @("build", "--release", "-p", "vodka-mgpu-offload") "Falha ao compilar vodka-mgpu-offload."

Write-Host "`n=== [5/7] Compilando vodka.exe (release) ===" -ForegroundColor Cyan
Invoke-NativeCommand "cargo" @("build", "--release", "-p", "larp") "Falha ao compilar larp (vodka.exe)."

if (-not $SkipLauncher) {
    Write-Host "`n=== [6/7] Compilando CaipiVodka.exe (Tauri release) ===" -ForegroundColor Cyan
    Push-Location (Join-Path $RepoRoot "launcher")
    try {
        Invoke-NativeCommand "pnpm" @("tauri", "build", "--no-bundle") "pnpm tauri build falhou."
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

$LauncherExe = $null
if (-not $SkipLauncher) {
    $LauncherCandidates = @(
        (Join-Path $RepoRoot "launcher\src-tauri\target\release\CaipiVodka.exe"),
        (Join-Path $RepoRoot "launcher\src-tauri\target\release\larp-launcher.exe"),
        (Join-Path $RepoRoot "launcher\src-tauri\target\release\vodka-launcher.exe"),
        (Join-Path $RepoRoot "launcher\src-tauri\target\release\Aperol Spritz.exe")
    )
    $LauncherExe = $LauncherCandidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $LauncherExe) { throw "CaipiVodka.exe nao foi encontrado apos a compilacao do Tauri." }
    Copy-Item -LiteralPath $LauncherExe -Destination (Join-Path $Dist "CaipiVodka.exe") -Force
}

if ($CopyRuntimesFrom) {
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

# Stage compiled shader replacements built by apps\larp\build.rs into dist-mgpu-test
# even when -CopyRuntimesFrom is omitted (updater.rs::shader_inventory requires them).
$DistShaders = Join-Path $Dist "shader-replace"
if (-not (Test-Path -LiteralPath $DistShaders -PathType Container)) {
    $BuiltShaderCandidates = @(
        (Join-Path $RepoRoot "target\release\shader-replace"),
        (Join-Path $RepoRoot "target\shader-replace")
    )
    $BuiltShaders = $BuiltShaderCandidates | Where-Object { Test-Path -LiteralPath $_ -PathType Container } | Select-Object -First 1
    if ($BuiltShaders) {
        Write-Host "  Copiando shader-replace compilado de $BuiltShaders..."
        Copy-Item -LiteralPath $BuiltShaders -Destination $DistShaders -Recurse -Force
    }
}

# Create the self-updater payload only after the real Windows build succeeds.
# It intentionally contains only paths allowed by updater.rs; user data and
# optional third-party runtime folders are never included in this update ZIP.
$CreatedUpdaterZip = $false
if (-not $SkipLauncher) {
    $Payload = Join-Path $env:TEMP "CaipiVodka-update-payload-$PID"
    if (Test-Path -LiteralPath $Payload) { Remove-Item -LiteralPath $Payload -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $Payload | Out-Null
    try {
        foreach ($Name in @("vodka.exe", "vodka_mgpu_offload.dll", "CaipiVodka.exe")) {
            $Source = Join-Path $Dist $Name
            if (-not (Test-Path -LiteralPath $Source -PathType Leaf)) { throw "Arquivo obrigatorio ausente para o atualizador: $Source" }
            Copy-Item -LiteralPath $Source -Destination (Join-Path $Payload $Name) -Force
        }
        foreach ($Name in @("LICENSE", "README.md", "CHANGELOG.md")) {
            $Source = Join-Path $RepoRoot $Name
            if (Test-Path -LiteralPath $Source -PathType Leaf) {
                Copy-Item -LiteralPath $Source -Destination (Join-Path $Payload $Name) -Force
            }
        }
        $Shaders = Join-Path $Dist "shader-replace"
        $HasDxil = (Test-Path -LiteralPath $Shaders -PathType Container) -and
            (@(Get-ChildItem -LiteralPath $Shaders -Filter "*.dxil" -File -ErrorAction SilentlyContinue).Count -gt 0)
        $UpdateZip = Join-Path $Dist "vodka-win64.zip"
        $Checksums = Join-Path $Dist "SHA256SUMS.txt"
        if (Test-Path -LiteralPath $UpdateZip) { Remove-Item -LiteralPath $UpdateZip -Force }
        if (Test-Path -LiteralPath $Checksums) { Remove-Item -LiteralPath $Checksums -Force }
        if ($HasDxil) {
            Copy-Item -LiteralPath $Shaders -Destination (Join-Path $Payload "shader-replace") -Recurse -Force
            Compress-Archive -Path (Join-Path $Payload "*") -DestinationPath $UpdateZip -CompressionLevel Optimal -Force
            $Hash = (Get-FileHash -LiteralPath $UpdateZip -Algorithm SHA256).Hash.ToLowerInvariant()
            Set-Content -LiteralPath $Checksums -Value "$Hash  vodka-win64.zip" -Encoding Ascii
            $CreatedUpdaterZip = $true

            # Export compiled release package automatically to the user's Desktop.
            try {
                $TauriConf = Join-Path $RepoRoot "launcher\src-tauri\tauri.conf.json"
                $ReleaseVer = "dev"
                if (Test-Path -LiteralPath $TauriConf -PathType Leaf) {
                    $ParsedConf = Get-Content -Raw -LiteralPath $TauriConf | ConvertFrom-Json
                    if ($ParsedConf.version) { $ReleaseVer = "$($ParsedConf.version)".Trim() }
                }
                $DesktopDir = [Environment]::GetFolderPath("Desktop")
                if ($DesktopDir -and (Test-Path -LiteralPath $DesktopDir -PathType Container)) {
                    $DesktopZip = Join-Path $DesktopDir "CaipiVodka-MultiGPU-v$ReleaseVer.zip"
                    $DesktopSums = Join-Path $DesktopDir "SHA256SUMS-v$ReleaseVer.txt"
                    Copy-Item -LiteralPath $UpdateZip -Destination $DesktopZip -Force
                    Copy-Item -LiteralPath $Checksums -Destination $DesktopSums -Force
                }
            } catch {
                Write-Warning "Nao foi possivel copiar o ZIP compilado para a Area de Trabalho: $_"
            }
        } else {
            Write-Warning "shader-replace\*.dxil ausente; vodka-win64.zip nao foi gerado porque updater.rs rejeita pacotes sem shader-replace."
        }
    } finally {
        if (Test-Path -LiteralPath $Payload) { Remove-Item -LiteralPath $Payload -Recurse -Force }
    }
}

Write-Host "`n=== Concluido! ===" -ForegroundColor Green
Write-Host "Arquivos de teste: $Dist" -ForegroundColor Green
Write-Host "  - vodka.exe (nucleo D3D12)"
Write-Host "  - vodka_mgpu_offload.dll (runtime MultiGPU)"
if (-not $SkipLauncher) {
    Write-Host "  - CaipiVodka.exe (launcher)"
    if ($CreatedUpdaterZip) {
        Write-Host "  - vodka-win64.zip (pacote do auto-atualizador)"
        Write-Host "  - SHA256SUMS.txt (checksum do pacote)"
        if ($DesktopZip -and (Test-Path -LiteralPath $DesktopZip -PathType Leaf)) {
            Write-Host "Copia na Area de Trabalho: $DesktopZip" -ForegroundColor Cyan
        }
    }
}
