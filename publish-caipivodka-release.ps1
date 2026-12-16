<#
.SYNOPSIS
Publica uma versao CaipiVodka no branch caipi-mgpu e cria a Release no GitHub.

.DESCRIPTION
Nao usa force-push nem altera tags existentes. Exige que o diretório esteja no
repositório e branch corretos e que o build do Windows tenha criado os assets.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^\d+\.\d+\.\d+$')]
    [string]$Version
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location -LiteralPath $RepoRoot
$ExpectedRepo = "https://github.com/williamaubin/caipi-vodka"
$ExpectedBranch = "caipi-mgpu"
$Tag = "v$Version"
$Zip = Join-Path $RepoRoot "dist-mgpu-test\vodka-win64.zip"
$Sums = Join-Path $RepoRoot "dist-mgpu-test\SHA256SUMS.txt"
$Notes = Join-Path $RepoRoot "RELEASE-NOTES-v$Version.md"

foreach ($Tool in @("git")) {
    if (-not (Get-Command $Tool -ErrorAction SilentlyContinue)) { throw "Ferramenta obrigatoria nao encontrada: $Tool" }
}
if (-not (Test-Path -LiteralPath $Zip -PathType Leaf)) { throw "Build ausente: $Zip. Rode primeiro .\build-mgpu.ps1" }
if (-not (Test-Path -LiteralPath $Sums -PathType Leaf)) { throw "Checksum ausente: $Sums. Rode novamente .\build-mgpu.ps1" }
if (-not (Test-Path -LiteralPath $Notes -PathType Leaf)) { throw "Release Notes ausentes: $Notes" }

# Verify the exact checksum manifest before any commit, push, or tag creation.
$ChecksumLine = (Get-Content -Raw -LiteralPath $Sums).Trim()
$ExpectedHash = ($ChecksumLine -split '\s+')[0].ToLowerInvariant()
$ActualHash = (Get-FileHash -LiteralPath $Zip -Algorithm SHA256).Hash.ToLowerInvariant()
if ($ExpectedHash -notmatch '^[0-9a-f]{64}$' -or $ActualHash -ne $ExpectedHash) {
    throw "O SHA-256 do ZIP nao confere com SHA256SUMS.txt. Rode novamente .\build-mgpu.ps1. Nada foi enviado."
}

$RemoteUrl = (& git remote get-url origin 2>$null)
if ($LASTEXITCODE -ne 0) { throw "Remote 'origin' nao encontrado." }
$RemoteUrl = $RemoteUrl.Trim() -replace '\.git$', ''
if ($RemoteUrl.TrimEnd('/') -ne $ExpectedRepo) {
    throw "O remote origin aponta para '$RemoteUrl'. Esperado: '$ExpectedRepo'. Nada foi enviado."
}
$Branch = (& git branch --show-current).Trim()
if ($Branch -ne $ExpectedBranch) {
    throw "Voce esta na branch '$Branch'. Troque para '$ExpectedBranch' antes de publicar. Nada foi enviado."
}

# Never overwrite an existing release tag. This avoids accidental tag rewrites.
& git rev-parse -q --verify "refs/tags/$Tag" *> $null
if ($LASTEXITCODE -eq 0) { throw "A tag $Tag ja existe localmente. O script nao vai sobrescreve-la." }
& git ls-remote --exit-code --tags origin "refs/tags/$Tag" *> $null
if ($LASTEXITCODE -eq 0) { throw "A tag $Tag ja existe no GitHub. Escolha uma nova versao." }

Write-Host "Repositorio: $ExpectedRepo" -ForegroundColor Cyan
Write-Host "Branch:      $ExpectedBranch" -ForegroundColor Cyan
Write-Host "Release:     $Tag" -ForegroundColor Cyan
Write-Host "Assets:      vodka-win64.zip + SHA256SUMS.txt" -ForegroundColor Cyan
Write-Host "`nArquivos que estao modificados / novos e podem entrar no commit:" -ForegroundColor Yellow
& git status --short
if ($LASTEXITCODE -ne 0) { throw "Nao foi possivel consultar git status." }
Write-Host "`nRevise a lista acima. O script vai incluir as alteracoes atuais no commit e enviar a branch e a tag sem force-push." -ForegroundColor Yellow
$Confirm = Read-Host "Digite PUBLICAR para continuar"
if ($Confirm -cne "PUBLICAR") { Write-Host "Cancelado. Nenhuma alteracao foi enviada." -ForegroundColor Yellow; exit 0 }

& git add -A
if ($LASTEXITCODE -ne 0) { throw "git add falhou." }
& git diff --cached --quiet
if ($LASTEXITCODE -ne 0) {
    & git commit -m "Release CaipiVodka MultiGPU $Tag"
    if ($LASTEXITCODE -ne 0) { throw "git commit falhou." }
} else {
    Write-Host "Nenhuma alteracao pendente para commit; usando o commit atual." -ForegroundColor DarkGray
}

& git push origin $ExpectedBranch
if ($LASTEXITCODE -ne 0) { throw "Push da branch falhou. A tag e a Release nao foram criadas." }
& git tag -a $Tag -m "CaipiVodka MultiGPU $Tag"
if ($LASTEXITCODE -ne 0) { throw "Criacao da tag $Tag falhou." }
& git push origin $Tag
if ($LASTEXITCODE -ne 0) { throw "Push da tag falhou. Verifique o GitHub antes de tentar novamente." }

if (Get-Command gh -ErrorAction SilentlyContinue) {
    & gh release create $Tag $Zip $Sums --title "CaipiVodka MultiGPU $Tag" --notes-file $Notes --target $ExpectedBranch
    if ($LASTEXITCODE -ne 0) { throw "A branch e a tag foram enviadas, mas a criacao da Release pelo gh falhou. Publique a Release manualmente no GitHub." }
    Write-Host "`nRelease $Tag publicada com sucesso no GitHub." -ForegroundColor Green
} else {
    Get-Content -Raw -LiteralPath $Notes | Set-Clipboard
    $Url = "https://github.com/williamaubin/caipi-vodka/releases/new?tag=$Tag&title=CaipiVodka%20MultiGPU%20$Version"
    Write-Host "`nBranch e tag enviadas. As Release Notes foram copiadas para a area de transferencia." -ForegroundColor Green
    Write-Host "Na pagina que vai abrir, anexe estes DOIS arquivos:" -ForegroundColor Yellow
    Write-Host "  $Zip"
    Write-Host "  $Sums"
    Write-Host "Depois cole as notas com Ctrl+V e clique em Publish release."
    Start-Process $Url
}
