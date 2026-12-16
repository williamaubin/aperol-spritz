<#
.SYNOPSIS
CaipiVodka v4.2.2 - recolor do launcher + build + zip de binarios + (opcional) publicacao no GitHub.

.DESCRIPTION
Etapas (rode na raiz do repositorio, mesma pasta de sempre):
  1. node scripts\caipi-recolor.mjs   -> laranja -> verde CaipiVodka, strings Aperol -> CaipiVodka (idempotente)
  2. build-mgpu.ps1                   -> dist-mgpu-test\{vodka.exe, vodka_mgpu_offload.dll, CaipiVodka.exe}
  3. Zip dos binarios na Area de Trabalho: CaipiVodka-<versao>-win64.zip
  Com -Publish (faca isso so depois de testar):
  4. Renomeia branch aperol-mgpu -> caipi-mgpu, aponta 'origin' para williamaubin/caipi-vodka,
     commita, cria a tag, faz push e cria a release no GitHub (se o 'gh' estiver instalado).

.EXAMPLE
powershell -ExecutionPolicy Bypass -File .\scripts\caipi-release.ps1
powershell -ExecutionPolicy Bypass -File .\scripts\caipi-release.ps1 -Publish -SkipBuild
#>
[CmdletBinding()]
param(
    [string]$Version = "v4.2.2",
    [string]$RepoUrl = "https://github.com/williamaubin/caipi-vodka.git",
    [string]$RepoSlug = "williamaubin/caipi-vodka",
    [string]$Branch = "caipi-mgpu",
    [string]$OldBranch = "aperol-mgpu",
    [switch]$SkipRecolor,
    [switch]$SkipBuild,
    [switch]$Publish
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $RepoRoot
$Desktop = [Environment]::GetFolderPath("Desktop")
$BinsZip = Join-Path $Desktop "CaipiVodka-$Version-win64.zip"

function Git {
    $old = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try {
        & git @args 2>&1 | ForEach-Object { Write-Host "$_" }
        if ($LASTEXITCODE -ne 0) { throw "git $($args -join ' ') falhou (codigo $LASTEXITCODE)" }
    } finally { $ErrorActionPreference = $old }
}
function GitOut {
    $old = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    try { return (& git @args 2>$null | Out-String).Trim() } finally { $ErrorActionPreference = $old }
}

# ---------------------------------------------------------------- 1. recolor
if (-not $SkipRecolor) {
    Write-Host "`n=== [1/4] Recolorindo launcher (laranja -> verde CaipiVodka) ===" -ForegroundColor Cyan
    if (-not (Get-Command node -ErrorAction SilentlyContinue)) { throw "Node.js nao encontrado no PATH." }
    & node (Join-Path $RepoRoot "scripts\caipi-recolor.mjs")
    if ($LASTEXITCODE -ne 0) { throw "caipi-recolor.mjs falhou." }
}

# ---------------------------------------------------------------- 2. build
if (-not $SkipBuild) {
    Write-Host "`n=== [2/4] Compilando (build-mgpu.ps1) ===" -ForegroundColor Cyan
    & powershell -ExecutionPolicy Bypass -File (Join-Path $RepoRoot "build-mgpu.ps1")
    if ($LASTEXITCODE -ne 0) { throw "build-mgpu.ps1 falhou - nada foi zipado/publicado." }
}

# ---------------------------------------------------------------- 3. zip
$Dist = Join-Path $RepoRoot "dist-mgpu-test"
$Files = @("vodka.exe", "vodka_mgpu_offload.dll", "CaipiVodka.exe") | ForEach-Object { Join-Path $Dist $_ }
$Missing = $Files | Where-Object { -not (Test-Path -LiteralPath $_) }
if ($Missing) { throw "Arquivos ausentes em dist-mgpu-test: $($Missing -join ', ')" }
Write-Host "`n=== [3/4] Zip dos binarios ===" -ForegroundColor Cyan
Compress-Archive -Force -Path $Files -DestinationPath $BinsZip
Write-Host "  $BinsZip" -ForegroundColor Green

if (-not $Publish) {
    Write-Host "`nPronto! Teste os binarios. Para subir no GitHub depois:" -ForegroundColor Green
    Write-Host "  powershell -ExecutionPolicy Bypass -File .\scripts\caipi-release.ps1 -Publish -SkipRecolor -SkipBuild"
    return
}

# ---------------------------------------------------------------- 4. git
Write-Host "`n=== [4/4] Publicando no GitHub ($RepoSlug / $Branch) ===" -ForegroundColor Cyan
if (-not (Test-Path -LiteralPath (Join-Path $RepoRoot ".git"))) { throw "Esta pasta nao e um repositorio git." }

$current = GitOut rev-parse --abbrev-ref HEAD
$hasNew = (GitOut branch --list $Branch)
$hasOld = (GitOut branch --list $OldBranch)
if (-not $hasNew -and $hasOld) {
    if ($current -eq $OldBranch) { Git branch -m $OldBranch $Branch }
    else { Git branch -m $OldBranch $Branch }
    Write-Host "  branch '$OldBranch' renomeada para '$Branch'" -ForegroundColor Gray
} elseif (-not $hasNew) {
    Git checkout -b $Branch
}
if ((GitOut rev-parse --abbrev-ref HEAD) -ne $Branch) { Git checkout $Branch }

$remotes = (GitOut remote)
if ($remotes -split "\s+" -contains "origin") { Git remote set-url origin $RepoUrl }
else { Git remote add origin $RepoUrl }
Write-Host "  origin -> $RepoUrl" -ForegroundColor Gray

Git add -A
if (GitOut status --porcelain) {
    Git commit -m "feat(brand): CaipiVodka $Version - rebrand (logo, icon, green launcher palette, repo move)"
} else {
    Write-Host "  nada novo para commitar." -ForegroundColor Yellow
}
if (-not (GitOut tag --list $Version)) { Git tag -a $Version -m "CaipiVodka $Version" }

Git push -u origin $Branch
if (GitOut branch --list upstream-main) { Git push origin upstream-main }
Git push origin --tags

$gh = Get-Command gh -ErrorAction SilentlyContinue
$Notes = Join-Path $RepoRoot "RELEASE-NOTES-$Version.md"
if ($gh) {
    $old = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    & gh repo edit $RepoSlug --default-branch $Branch 2>&1 | ForEach-Object { Write-Host "$_" }
    & gh release create $Version $BinsZip --repo $RepoSlug --target $Branch --title "CaipiVodka $Version" --notes-file $Notes 2>&1 | ForEach-Object { Write-Host "$_" }
    $ErrorActionPreference = $old
} else {
    Write-Host "`n'gh' nao instalado - crie a release manualmente:" -ForegroundColor Yellow
    Write-Host "  https://github.com/$RepoSlug/releases/new?tag=$Version&target=$Branch&title=CaipiVodka%20$Version"
    Write-Host "  Notas : $Notes"
    Write-Host "  Anexo : $BinsZip"
    try { Get-Content -LiteralPath $Notes -Raw | Set-Clipboard; Write-Host "  (notas copiadas para a area de transferencia)" } catch {}
}
Write-Host "`nConcluido! https://github.com/$RepoSlug" -ForegroundColor Green
