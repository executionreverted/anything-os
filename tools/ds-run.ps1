# Runs one implementation task with OpenCode + DeepSeek Flash (free) and logs it.
# Usage: powershell -File tools\ds-run.ps1 -Name <task> -PromptFile <file>
# Log: .ds\<task>.log (ends with "EXIT <code>"); the hang check looks at the log's last write time.
param([Parameter(Mandatory)][string]$Name, [Parameter(Mandatory)][string]$PromptFile)
$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
New-Item -ItemType Directory -Force (Join-Path $root '.ds') | Out-Null
$log = Join-Path $root ".ds\$Name.log"
# The key stays in this process's environment only; it is never printed.
$line = Get-Content (Join-Path $root '.env') | Where-Object { $_ -like 'OPENCODE_API_KEY=*' } | Select-Object -First 1
if ($line) { $env:OPENCODE_API_KEY = ($line -split '=', 2)[1] }
"START $(Get-Date -Format s) $Name" | Out-File -Encoding utf8 $log
# Every output line is appended as UTF-8 (PowerShell 5.1 would otherwise write UTF-16).
& opencode run -m opencode/deepseek-v4.1-flash-free (Get-Content -Raw $PromptFile) 2>&1 | ForEach-Object { "$_" } | Out-File -Encoding utf8 -Append $log
"EXIT $LASTEXITCODE $(Get-Date -Format s)" | Out-File -Encoding utf8 -Append $log
