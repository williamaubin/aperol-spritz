<#
.SYNOPSIS
Ferramenta diaria de sincronizacao do fork Aperol Spritz MultiGPU com o repositorio oficial (upstream).

.DESCRIPTION
Modos disponiveis (-Mode):
  - inspect      : (Padrao, somente leitura) Baixa novidades do criador, gera relatorio em
                   sync-reports/report-*.md e testa em memoria quais arquivos terao conflito.
  - apply        : Cria uma branch segura 'sync/upstream-YYYYMMDD-HHmmss' a partir de aperol-mgpu
                   e aplica as atualizacoes do criador. Se houver conflito, empacota os diffs
                   em sync-reports/conflicts-*.zip para resolucao rapida.
  - promote      : Promove a branch 'sync/*' ja testada e compilada para 'aperol-mgpu' (e
                   opcionalmente envia tudo para o seu GitHub com -Push).
  - export-patch : Exporta o diff completo do Aperol Spritz vs upstream em sync-reports/.

.PARAMETER Mode
inspect | apply | promote | export-patch (Padrao: inspect)

.PARAMETER Strategy
merge | rebase (usado em -Mode apply; Padrao: merge, recomendado para forks no GitHub)

.PARAMETER UpstreamRemote
Nome do remote oficial do criador. Padrao: upstream

.PARAMETER UpstreamBranch
Nome da branch do criador (se vazio, detecta automaticamente).

.PARAMETER AperolBranch
Nome da branch do seu fork. Padrao: aperol-mgpu

.PARAMETER OriginRemote
Nome do remote do seu fork no GitHub. Padrao: origin

.PARAMETER Push
Quando usado com -Mode promote, envia upstream-main e aperol-mgpu para o OriginRemote.

.PARAMETER KeepSyncBranch
Quando usado com -Mode promote, mantem a branch temporaria sync/* em vez de apaga-la.
#>
[CmdletBinding()]
param(
    [ValidateSet("inspect", "apply", "promote", "export-patch")]
    [string]$Mode = "inspect",

    [ValidateSet("merge", "rebase")]
    [string]$Strategy = "merge",

    [string]$UpstreamRemote = "upstream",

    [string]$UpstreamBranch = "",

    [string]$AperolBranch = "aperol-mgpu",

    [string]$OriginRemote = "origin",

    [switch]$Push,

    [switch]$KeepSyncBranch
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

function Get-GitLines {
    param(
        [Parameter(ValueFromRemainingArguments = $true)]
        [string[]]$GitArgs
    )
    $out = & git @GitArgs
    if ($LASTEXITCODE -ne 0) {
        return @()
    }
    if (-not $out) {
        return @()
    }
    return @($out | ForEach-Object { $_.ToString() } | Where-Object { $_ -ne "" })
}

function Resolve-UpstreamBranch([string]$Remote, [string]$Explicit) {
    if (-not [string]::IsNullOrWhiteSpace($Explicit)) {
        return $Explicit
    }
    $symRef = (& git symbolic-ref "refs/remotes/$Remote/HEAD" 2>$null)
    if ($LASTEXITCODE -eq 0 -and $symRef) {
        return ($symRef.Trim() -replace "^refs/remotes/$Remote/", "")
    }
    foreach ($candidate in @("main", "master")) {
        & git show-ref --verify --quiet "refs/remotes/$Remote/$candidate"
        if ($LASTEXITCODE -eq 0) {
            return $candidate
        }
    }
    throw "Nao foi possivel detectar a branch padrao de '$Remote'. Passe -UpstreamBranch <nome>."
}

function Write-ReportAndInspect {
    param(
        [string]$ReportsDir,
        [string]$Timestamp,
        [string]$UpstreamRef,
        [string]$AperolRef,
        [string]$MergeBase
    )

    $newCountRaw = (& git rev-list --count "$MergeBase..$UpstreamRef").Trim()
    $newCount = [int]$newCountRaw
    $commits = Get-GitLines log --date=short --pretty=format:"- %h (%ad) %s [%an]" "$MergeBase..$UpstreamRef"
    $upstreamFilesStatus = Get-GitLines diff --name-status "$MergeBase..$UpstreamRef"
    $upstreamFiles = Get-GitLines diff --name-only "$MergeBase..$UpstreamRef"
    $aperolFiles = Get-GitLines diff --name-only "$MergeBase..$AperolRef"

    $aperolSet = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::OrdinalIgnoreCase)
    foreach ($f in $aperolFiles) { [void]$aperolSet.Add($f) }

    $overlap = @()
    foreach ($f in $upstreamFiles) {
        if ($aperolSet.Contains($f)) {
            $overlap += $f
        }
    }

    # Teste de merge em memoria (Git 2.38+ suporta merge-tree --write-tree --name-only)
    $predictedConflicts = @()
    $dryRunSupported = $false
    $mtOut = & git merge-tree --write-tree --name-only $AperolRef $UpstreamRef 2>$null
    $mtCode = $LASTEXITCODE
    if ($mtCode -eq 0) {
        $dryRunSupported = $true
        $predictedConflicts = @()
    } elseif ($mtCode -eq 1 -and $mtOut) {
        $dryRunSupported = $true
        # Linhas apos o SHA da arvore ate a primeira linha vazia sao arquivos em conflito
        $idx = 0
        foreach ($line in $mtOut) {
            if ($idx -eq 0) { $idx++; continue }
            $trimmed = $line.ToString().Trim()
            if ($trimmed -eq "") { break }
            $predictedConflicts += $trimmed
            $idx++
        }
    }

    $reportPath = Join-Path $ReportsDir "report-$Timestamp.md"
    $sb = New-Object System.Text.StringBuilder
    [void]$sb.AppendLine("# Relatorio de Sincronizacao Upstream - $Timestamp")
    [void]$sb.AppendLine("")
    [void]$sb.AppendLine("- **Upstream:** ``$UpstreamRef``")
    [void]$sb.AppendLine("- **Fork:** ``$AperolRef``")
    [void]$sb.AppendLine("- **Base comum (merge-base):** ``$MergeBase``")
    [void]$sb.AppendLine("- **Novos commits do criador:** **$newCount**")
    [void]$sb.AppendLine("- **Arquivos alterados pelo criador:** $($upstreamFiles.Count)")
    [void]$sb.AppendLine("- **Arquivos alterados pelo Aperol Spritz:** $($aperolFiles.Count)")
    [void]$sb.AppendLine("- **Arquivos editados por AMBOS (zona de atencao):** $($overlap.Count)")
    if ($dryRunSupported) {
        [void]$sb.AppendLine("- **Conflitos reais previstos (dry-run Git):** **$($predictedConflicts.Count)**")
    }
    [void]$sb.AppendLine("")

    [void]$sb.AppendLine("## 1. Novos commits do criador")
    if ($commits.Count -eq 0) {
        [void]$sb.AppendLine("_Nenhum commit novo no upstream._")
    } else {
        foreach ($c in $commits) { [void]$sb.AppendLine($c) }
    }
    [void]$sb.AppendLine("")

    [void]$sb.AppendLine("## 2. Arquivos editados por AMBOS (criador + Aperol Spritz)")
    if ($overlap.Count -eq 0) {
        [void]$sb.AppendLine("_Nenhuma sobreposicao! Merge deve ser 100% automatico._")
    } else {
        foreach ($f in $overlap) {
            $tag = if ($dryRunSupported -and ($predictedConflicts -contains $f)) { " **[CONFLITO REAL]**" } elseif ($dryRunSupported) { " _(auto-merge limpo)_" } else { "" }
            [void]$sb.AppendLine("- ``$f``$tag")
        }
    }
    [void]$sb.AppendLine("")

    if ($dryRunSupported -and $predictedConflicts.Count -gt 0) {
        [void]$sb.AppendLine("## 3. Conflitos reais previstos pelo Git")
        foreach ($cf in $predictedConflicts) {
            [void]$sb.AppendLine("- ``$cf``")
        }
        [void]$sb.AppendLine("")
    }

    [void]$sb.AppendLine("## 4. Todos os arquivos alterados pelo criador")
    if ($upstreamFilesStatus.Count -eq 0) {
        [void]$sb.AppendLine("_Nenhum._")
    } else {
        [void]$sb.AppendLine('```')
        foreach ($line in $upstreamFilesStatus) { [void]$sb.AppendLine($line) }
        [void]$sb.AppendLine('```')
    }

    Set-Content -LiteralPath $reportPath -Value $sb.ToString() -Encoding UTF8

    return [PSCustomObject]@{
        NewCount           = $newCount
        Commits            = $commits
        UpstreamFilesCount = $upstreamFiles.Count
        AperolFilesCount   = $aperolFiles.Count
        Overlap            = $overlap
        DryRunSupported    = $dryRunSupported
        PredictedConflicts = $predictedConflicts
        ReportPath         = $reportPath
    }
}

Require-Tool "git" "Instale o Git for Windows."

$RepoRoot = (& git rev-parse --show-toplevel 2>$null)
if ($LASTEXITCODE -ne 0 -or [string]::IsNullOrWhiteSpace($RepoRoot)) {
    throw "Execute este script dentro do repositorio Git do Aperol Spritz."
}
$RepoRoot = $RepoRoot.Trim()

Push-Location -LiteralPath $RepoRoot
try {
    $ReportsDir = Join-Path $RepoRoot "sync-reports"
    New-Item -ItemType Directory -Force -Path $ReportsDir | Out-Null
    $Timestamp = Get-Date -Format "yyyyMMdd-HHmmss"

    # Valida se o remote upstream existe
    & git remote get-url $UpstreamRemote 2>$null | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "Remote '$UpstreamRemote' nao encontrado. Rode init-aperol-fork.ps1 ou 'git remote add upstream <URL>'."
    }

    if ($Mode -eq "export-patch") {
        $UpstreamBranch = Resolve-UpstreamBranch -Remote $UpstreamRemote -Explicit $UpstreamBranch
        $upstreamRef = "$UpstreamRemote/$UpstreamBranch"
        $mergeBase = (& git merge-base $AperolBranch $upstreamRef).Trim()
        if ($LASTEXITCODE -ne 0) {
            throw "Nao foi possivel achar merge-base entre '$AperolBranch' e '$upstreamRef'."
        }
        $patchFile = Join-Path $ReportsDir "aperol-spritz-$Timestamp.patch"
        $filesFile = Join-Path $ReportsDir "aperol-spritz-files-$Timestamp.txt"
        $commitsFile = Join-Path $ReportsDir "aperol-spritz-commits-$Timestamp.txt"

        Write-Host "=== Exportando patch limpo do Aperol Spritz ===" -ForegroundColor Cyan
        Write-Host "  Base: $mergeBase -> $AperolBranch" -ForegroundColor Gray

        Invoke-Git diff --binary "--output=$patchFile" "$mergeBase..$AperolBranch"
        $filesOut = Get-GitLines diff --name-status "$mergeBase..$AperolBranch"
        Set-Content -LiteralPath $filesFile -Value ($filesOut -join "`r`n") -Encoding UTF8
        $commitsOut = Get-GitLines log --oneline "$mergeBase..$AperolBranch"
        Set-Content -LiteralPath $commitsFile -Value ($commitsOut -join "`r`n") -Encoding UTF8

        Write-Host "`nArquivos gerados:" -ForegroundColor Green
        Write-Host "  - $patchFile"
        Write-Host "  - $filesFile"
        Write-Host "  - $commitsFile"
        return
    }

    if ($Mode -eq "promote") {
        $currentBranch = (& git rev-parse --abbrev-ref HEAD).Trim()
        if (-not $currentBranch.StartsWith("sync/")) {
            throw "Para usar -Mode promote, voce precisa estar em uma branch 'sync/*' (atual: '$currentBranch')."
        }
        $dirty = (& git status --porcelain)
        if ($dirty) {
            throw "Existem alteracoes ou conflitos nao commitados na branch '$currentBranch'. Resolva e faca commit antes de promover."
        }

        Write-Host "=== Promovendo '$currentBranch' para '$AperolBranch' ===" -ForegroundColor Cyan
        Invoke-Git checkout $AperolBranch
        & git merge --ff-only $currentBranch
        if ($LASTEXITCODE -ne 0) {
            Write-Host "AVISO: Fast-forward nao foi possivel (ex: uso de -Strategy rebase)." -ForegroundColor Yellow
            Write-Host "Se voce usou rebase e testou tudo, atualize manualmente com:" -ForegroundColor Yellow
            Write-Host "  git reset --hard $currentBranch" -ForegroundColor White
            Write-Host "  git push --force-with-lease $OriginRemote $AperolBranch" -ForegroundColor White
            return
        }

        if (-not $KeepSyncBranch) {
            Invoke-Git branch -d $currentBranch
        }
        Write-Host "Branch '$AperolBranch' atualizada com sucesso!" -ForegroundColor Green

        if ($Push) {
            & git remote get-url $OriginRemote 2>$null | Out-Null
            if ($LASTEXITCODE -ne 0) {
                throw "Remote '$OriginRemote' nao configurado. Rode: git remote add $OriginRemote <URL-DO-SEU-GITHUB>"
            }
            Write-Host "`nEnviando para '$OriginRemote'..." -ForegroundColor Cyan
            & git show-ref --verify --quiet "refs/heads/upstream-main"
            if ($LASTEXITCODE -eq 0) {
                Invoke-Git push $OriginRemote upstream-main
            }
            Invoke-Git push $OriginRemote $AperolBranch
            Write-Host "Push concluido com sucesso!" -ForegroundColor Green
        } else {
            Write-Host "Dica: para enviar ao seu GitHub agora, rode:" -ForegroundColor Cyan
            Write-Host "  git push $OriginRemote upstream-main $AperolBranch"
        }
        return
    }

    # Modos 'inspect' e 'apply' precisam de fetch do upstream
    Write-Host "=== [1/3] Buscando atualizacoes do criador ($UpstreamRemote) ===" -ForegroundColor Cyan
    Invoke-Git fetch $UpstreamRemote --tags --prune
    $UpstreamBranch = Resolve-UpstreamBranch -Remote $UpstreamRemote -Explicit $UpstreamBranch
    $upstreamRef = "$UpstreamRemote/$UpstreamBranch"

    & git show-ref --verify --quiet "refs/heads/$AperolBranch"
    if ($LASTEXITCODE -ne 0) {
        throw "Branch local '$AperolBranch' nao encontrada."
    }

    $mergeBase = (& git merge-base $AperolBranch $upstreamRef).Trim()
    if ($LASTEXITCODE -ne 0) {
        throw "Nao foi possivel achar merge-base entre '$AperolBranch' e '$upstreamRef'."
    }

    Write-Host "`n=== [2/3] Analisando diferencas entre upstream e Aperol Spritz ===" -ForegroundColor Cyan
    $info = Write-ReportAndInspect `
        -ReportsDir $ReportsDir `
        -Timestamp $Timestamp `
        -UpstreamRef $upstreamRef `
        -AperolRef $AperolBranch `
        -MergeBase $mergeBase

    Write-Host "  Novos commits do criador : $($info.NewCount)" -ForegroundColor $(if ($info.NewCount -gt 0) { "Yellow" } else { "Green" })
    Write-Host "  Arquivos do criador      : $($info.UpstreamFilesCount)"
    Write-Host "  Arquivos do Aperol       : $($info.AperolFilesCount)"
    Write-Host "  Editados por ambos       : $($info.Overlap.Count)" -ForegroundColor $(if ($info.Overlap.Count -gt 0) { "Yellow" } else { "Green" })
    if ($info.DryRunSupported) {
        Write-Host "  Conflitos reais previstos: $($info.PredictedConflicts.Count)" -ForegroundColor $(if ($info.PredictedConflicts.Count -gt 0) { "Red" } else { "Green" })
    }
    Write-Host "  Relatorio salvo em       : $($info.ReportPath)" -ForegroundColor Cyan

    if ($info.NewCount -eq 0) {
        Write-Host "`nSeu fork ja esta 100% atualizado com '$upstreamRef'!" -ForegroundColor Green
        return
    }

    Write-Host "`nUltimos commits novos do criador:" -ForegroundColor Cyan
    $info.Commits | Select-Object -First 20 | ForEach-Object { Write-Host "  $_" }
    if ($info.Commits.Count -gt 20) {
        Write-Host "  ... (+$($info.Commits.Count - 20) commits no relatorio completo)" -ForegroundColor Gray
    }

    if ($info.PredictedConflicts.Count -gt 0) {
        Write-Host "`nArquivos com conflito real previsto:" -ForegroundColor Red
        foreach ($cf in $info.PredictedConflicts) { Write-Host "  - $cf" -ForegroundColor Red }
    } elseif ($info.Overlap.Count -gt 0) {
        Write-Host "`nArquivos tocados por ambos (sem conflito previsto):" -ForegroundColor Yellow
        foreach ($ov in $info.Overlap) { Write-Host "  - $ov" -ForegroundColor Yellow }
    }

    if ($Mode -eq "inspect") {
        Write-Host "`nModo 'inspect' concluido (nenhum arquivo alterado)." -ForegroundColor Green
        Write-Host "Para aplicar em uma branch de teste segura, rode:" -ForegroundColor Cyan
        Write-Host "  powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode apply"
        return
    }

    # Modo 'apply'
    Write-Host "`n=== [3/3] Aplicando atualizacoes em branch de teste segura ===" -ForegroundColor Cyan
    $dirty = (& git status --porcelain)
    if ($dirty) {
        throw "Working tree nao esta limpo! Salve/commite suas alteracoes antes de rodar -Mode apply."
    }

    # Atualiza branch espelho upstream-main
    Invoke-Git branch -f upstream-main $upstreamRef

    $syncBranch = "sync/upstream-$Timestamp"
    Invoke-Git checkout -b $syncBranch $AperolBranch
    Write-Host "  Branch de teste criada: $syncBranch (estrategia: $Strategy)" -ForegroundColor Gray

    $hadConflict = $false
    if ($Strategy -eq "merge") {
        & git merge --no-edit $upstreamRef
        if ($LASTEXITCODE -ne 0) { $hadConflict = $true }
    } else {
        & git rebase $upstreamRef
        if ($LASTEXITCODE -ne 0) { $hadConflict = $true }
    }

    if (-not $hadConflict) {
        Write-Host "`n================================================================" -ForegroundColor Green
        Write-Host "SUCESSO! Atualizacao aplicada SEM CONFLITOS em '$syncBranch'!" -ForegroundColor Green
        Write-Host "================================================================" -ForegroundColor Green
        Write-Host "Proximos passos:" -ForegroundColor Cyan
        Write-Host "  1. Compile e teste:  powershell -ExecutionPolicy Bypass -File .\build-mgpu.ps1"
        Write-Host "  2. Se ficar 100%, promova e suba pro seu GitHub:"
        Write-Host "                       powershell -ExecutionPolicy Bypass -File .\scripts\sync-upstream.ps1 -Mode promote -Push"
        return
    }

    # Houve conflitos: empacota tudo que precisamos para resolver em minutos
    $conflicts = Get-GitLines diff --name-only --diff-filter=U
    $bundleDir = Join-Path $ReportsDir "conflicts-$Timestamp"
    $bundleZip = Join-Path $ReportsDir "conflicts-$Timestamp.zip"
    New-Item -ItemType Directory -Force -Path $bundleDir | Out-Null

    Copy-Item -LiteralPath $info.ReportPath -Destination (Join-Path $bundleDir "sync-report.md") -Force
    Set-Content -LiteralPath (Join-Path $bundleDir "conflicts-summary.txt") -Value ($conflicts -join "`r`n") -Encoding UTF8

    foreach ($cf in $conflicts) {
        $safeRel = $cf -replace '/', '\'
        $destConflicted = Join-Path (Join-Path $bundleDir "conflicted") $safeRel
        $destUpDiff = Join-Path (Join-Path $bundleDir "upstream-diff") "$safeRel.patch"
        $destApDiff = Join-Path (Join-Path $bundleDir "aperol-diff") "$safeRel.patch"

        foreach ($d in @((Split-Path -Parent $destConflicted), (Split-Path -Parent $destUpDiff), (Split-Path -Parent $destApDiff))) {
            New-Item -ItemType Directory -Force -Path $d | Out-Null
        }

        $absCf = Join-Path $RepoRoot $safeRel
        if (Test-Path -LiteralPath $absCf) {
            Copy-Item -LiteralPath $absCf -Destination $destConflicted -Force
        }
        & git diff "--output=$destUpDiff" "$mergeBase..$upstreamRef" -- $cf
        & git diff "--output=$destApDiff" "$mergeBase..$AperolBranch" -- $cf
    }

    if (Test-Path -LiteralPath $bundleZip) { Remove-Item -LiteralPath $bundleZip -Force }
    Compress-Archive -Path (Join-Path $bundleDir "*") -DestinationPath $bundleZip -Force

    Write-Host "`n================================================================" -ForegroundColor Yellow
    Write-Host "CONFLITOS DETECTADOS em $($conflicts.Count) arquivo(s) na branch '$syncBranch'" -ForegroundColor Yellow
    Write-Host "Sua branch '$AperolBranch' continua 100% INTACTA!" -ForegroundColor Green
    Write-Host "================================================================" -ForegroundColor Yellow
    foreach ($cf in $conflicts) {
        Write-Host "  - $cf" -ForegroundColor Red
    }
    Write-Host "`nPacote pronto para resolucao criado em:" -ForegroundColor Cyan
    Write-Host "  $bundleZip" -ForegroundColor White
    Write-Host "`nVoce tem 3 opcoes agora:" -ForegroundColor Cyan
    Write-Host "  A) Resolver no VS Code, rodar 'git add -A' e 'git commit' (ou 'git rebase --continue'),"
    Write-Host "     testar com .\build-mgpu.ps1 e depois rodar: .\scripts\sync-upstream.ps1 -Mode promote -Push"
    Write-Host "  B) Enviar o arquivo '$bundleZip' no chat com o Gemini para receber os arquivos resolvidos!"
    Write-Host "  C) Cancelar e voltar para '$AperolBranch':"
    if ($Strategy -eq "merge") {
        Write-Host "     git merge --abort; git checkout $AperolBranch; git branch -D $syncBranch"
    } else {
        Write-Host "     git rebase --abort; git checkout $AperolBranch; git branch -D $syncBranch"
    }
}
finally {
    Pop-Location
}
