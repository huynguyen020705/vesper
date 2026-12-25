$ErrorActionPreference = "Stop"

function Write-Allow {
    Write-Output '{"decision":"allow"}'
    exit 0
}

try {
    $rawInput = [Console]::In.ReadToEnd()
    if ([string]::IsNullOrWhiteSpace($rawInput)) {
        Write-Allow
    }

    $payload = $rawInput | ConvertFrom-Json
    if ($null -eq $payload) {
        Write-Allow
    }

    if ($payload.terminationReason -ne "NO_TOOL_CALL") {
        Write-Allow
    }

    if ($payload.continuationActive -eq $true) {
        Write-Allow
    }

    $repoRoot = if (-not [string]::IsNullOrWhiteSpace($payload.cwd)) {
        [string]$payload.cwd
    } else {
        Split-Path -Parent $PSScriptRoot
    }

    $statusLines = & git -C $repoRoot status --porcelain --untracked-files=all 2>$null
    if ($LASTEXITCODE -ne 0 -or -not $statusLines) {
        Write-Allow
    }

    $paths = @()
    foreach ($line in $statusLines) {
        if ($line.Length -lt 4) { continue }
        $entry = $line.Substring(3).Trim()
        if ($entry -match ' -> ') {
            $entry = ($entry -split ' -> ')[-1].Trim()
        }
        $entry = $entry.Trim('"').Replace('\', '/')
        if (-not [string]::IsNullOrWhiteSpace($entry)) {
            $paths += $entry
        }
    }

    if ($paths.Count -eq 0) {
        Write-Allow
    }

    if ($paths -contains 'PROJECT_CONTEXT.md') {
        Write-Allow
    }

    $codePattern = '^(src/|src-tauri/src/|src-tauri/Cargo\.toml$|src-tauri/tauri\.conf\.json$|src-tauri/capabilities/|package\.json$|vite\.config\.ts$|tsconfig\.json$|\.github/workflows/)'
    $hasCodeChanges = $false
    foreach ($p in $paths) {
        if ($p -match $codePattern) {
            $hasCodeChanges = $true
            break
        }
    }

    if ($hasCodeChanges) {
        $result = [ordered]@{
            decision = "continue"
            reason   = "Code or config files changed while PROJECT_CONTEXT.md was not updated. Review whether PROJECT_CONTEXT.md needs updating for any architectural, file-map, IPC, schema, dependency, or gotcha changes; if edits were purely internal/trivial, you may proceed without editing it."
        }
        Write-Output ($result | ConvertTo-Json -Compress)
        exit 0
    }

    Write-Allow
} catch {
    Write-Allow
}
