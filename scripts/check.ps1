# PatchWork gate: fmt, clippy, tests, architecture check, Lean proofs, Bend kernels.
# Usage: pwsh scripts/check.ps1   (or: powershell -ExecutionPolicy Bypass -File scripts/check.ps1)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

$lake = Join-Path $env:USERPROFILE '.elan\bin\lake.exe'
if (-not (Test-Path $lake)) { $lake = 'lake' }

function Step([string]$name, [scriptblock]$body) {
    Write-Host "==> $name" -ForegroundColor Cyan
    & $body
    if ($LASTEXITCODE -ne 0) { Write-Host "FAILED: $name" -ForegroundColor Red; exit $LASTEXITCODE }
}

Step 'cargo fmt' { cargo fmt --all -- --check }
Step 'cargo clippy' { cargo clippy --all-targets --locked -- -D warnings }
Step 'cargo test' { cargo test --locked }
Step 'patchwork check' { cargo run -q --locked -p patchwork-cli -- check }
Step 'patchwork plugins' { cargo run -q --locked -p patchwork-cli -- plugins --plugins plugins --plugins examples/plugins | Out-Null }
Step 'example documents' { cargo run -q --locked -p patchwork-cli -- validate examples/aws-shop.acf --plugins plugins --plugins examples/plugins }
Step 'architecture scene' { cargo run -q --locked -p patchwork-cli -- scene architecture/patchwork.acf --focus sys.patchwork | Out-Null }
Step 'render scene' { cargo run -q --locked -p patchwork-cli -- scene examples/aws-shop.acf --focus sys.shop --plugins plugins --plugins examples/plugins | Out-Null }
Step 'isolation plan' { cargo run -q --locked -p patchwork-cli -- session plan --select sys.workspace,sys.index | Out-Null }
Step 'work space' { cargo run -q --locked -p patchwork-cli -- workspace | Out-Null }
Step 'render profiles' { cargo run -q --locked -p patchwork-cli -- render-profiles examples/aws-shop.acf --plugins plugins --plugins examples/plugins }
Step 'shared editor snapshot' { node vendor/shared-text-editor/scripts/verify-snapshot.mjs }
Step 'reference index' { python -I scripts/check_reference_index.py }
Step 'lean (lake build)' { Push-Location proofs; & $lake build; $code = $LASTEXITCODE; Pop-Location; $global:LASTEXITCODE = $code }
Step 'bend kernels' { Get-ChildItem analysis/bend -Filter *.bend | ForEach-Object { bend run-rs $_.FullName; if ($LASTEXITCODE -ne 0) { return } } }

Write-Host 'All checks passed.' -ForegroundColor Green
