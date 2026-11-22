<#
.SYNOPSIS
Run `pex <logs> compare` with only stat, once per delta in $Deltas, writing
<OutDir>/delta-<d>.csv per delta. 'auto' runs without --delta (margin from kappa).
Then plots them to <OutDir>/deltas.pdf with plot.py (via uv), unless -NoPlot.

.EXAMPLE
./experiments/delta_effect/stat_deltas.ps1 -Logs ./logs -OutDir ./stat-out
#>
param(
    # A log file or a directory of logs
    [string] $Logs = '../../logs',
    [string] $OutDir = './stat-out',
    [string] $Pex = '../../target/release/pex.exe',
    # Skip `cargo build`
    [switch] $NoBuild,
    # Skip plotting the results with plot.py
    [switch] $NoPlot
)

# Strings, so that the decimal separator does not depend on the locale
# $Deltas = @('auto', '0.001', '0.005', '0.01', '0.02', '0.05', '0.1')
# $Deltas = @(
#     '0.01',
#     '0.05',
#     '0.06',
#     '0.07',
#     '0.08',
#     '0.09',
#     '0.1',
#     '0.2',
#     '0.3',
#     '0.4',
#     '0.5',
#     '0.6',
#     '0.7',
#     '0.8',
#     '0.9',
#     '1.0'
# )
$Deltas = @(
    '0.05',
    '0.1',
    '0.15'
    '0.2',
    '0.25'
    '0.3',
    '0.4',
    '0.5',
    '0.6',
    '0.7',
    '0.8',
    '0.9',
    '1.0'
)

# The stat options of the eval (experiments/related_work/pex-compare.sh)
# Always an array: splatting a single string passes its characters one by one
$StatOpts = @(
    '--single-unit-rows'
    '--drop-implied'
)

$ErrorActionPreference = 'Stop'
if (-not $NoBuild) {
    cargo build --release --features cli
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
}
New-Item -ItemType Directory -Force $OutDir | Out-Null

$skip = 'cc', 'pruned', 'flattening', 'divergence', 'leading' | ForEach-Object { '--skip', $_ }
foreach ($delta in $Deltas) {
    $csv = Join-Path $OutDir "delta-$delta.csv"
    # compare appends, so start each delta afresh
    Remove-Item $csv -ErrorAction SilentlyContinue
    $deltaArg = if ($delta -eq 'auto') { @() } else { @('--delta', $delta) }
    Write-Host "=== delta $delta -> $csv"
    & $Pex $Logs compare --only stat @deltaArg @StatOpts --csv $csv
    if ($LASTEXITCODE -ne 0) { Write-Warning "delta ${delta}: pex exited with $LASTEXITCODE" }
}

if (-not $NoPlot) {
    uv run (Join-Path $PSScriptRoot 'plot.py') $OutDir
    if ($LASTEXITCODE -ne 0) { Write-Warning "plot.py exited with $LASTEXITCODE" }
}
