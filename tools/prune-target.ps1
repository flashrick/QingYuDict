# Deletes stale build outputs from the build directory and keeps the current ones.
#
# The build directory is the one cargo uses: build\ in the main project root
# when .cargo\config.toml there sets target-dir (every worktree under
# .claude\worktrees\ shares it), otherwise target\. Outputs of another
# checkout count as stale, so the directory only ever holds one build.
#
# Run it after each build / clippy / test round. It asks cargo which outputs
# are current (that part is fast because everything was just built), then
# deletes every artifact, build-script dir and fingerprint whose hash is not
# current, and trims incremental caches to the newest session.
#
#   powershell -File tools\prune-target.ps1            # debug profile
#   powershell -File tools\prune-target.ps1 -Release   # also prune <build dir>\release
#   powershell -File tools\prune-target.ps1 -DryRun    # list, delete nothing
param([switch]$Release, [switch]$DryRun)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$hashRe = '-([0-9a-f]{16})(?=[.\\/]|$)'

$ErrorActionPreference = 'Continue'
$meta = (& cargo metadata --format-version 1 --no-deps 2>$null) -join "`n"
$ErrorActionPreference = 'Stop'
if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
$targetDir = ($meta | ConvertFrom-Json).target_directory

function Get-LiveHashes([string[]]$cargoArgs) {
    $set = New-Object 'System.Collections.Generic.HashSet[string]'
    # PowerShell 5.1 turns cargo's stderr progress lines into errors; ignore them.
    $ErrorActionPreference = 'Continue'
    $full = @($cargoArgs[0], '--message-format=json') + @($cargoArgs | Select-Object -Skip 1)
    $lines = & cargo @full 2>$null
    $ErrorActionPreference = 'Stop'
    if ($LASTEXITCODE -ne 0) { throw "cargo $($cargoArgs -join ' ') failed; fix the build before pruning" }
    foreach ($line in $lines) {
        if (-not $line.StartsWith('{')) { continue }
        $msg = $line | ConvertFrom-Json
        $paths = @()
        if ($msg.reason -eq 'compiler-artifact') { $paths += $msg.filenames; if ($msg.executable) { $paths += $msg.executable } }
        elseif ($msg.reason -eq 'build-script-executed') { $paths += $msg.out_dir }
        foreach ($p in $paths) { foreach ($m in [regex]::Matches([string]$p, $hashRe)) { [void]$set.Add($m.Groups[1].Value) } }
    }
    return ,$set
}

function Remove-Stale([string]$profileDir, $live) {
    if (-not (Test-Path $profileDir)) { return 0 }
    $freed = 0
    $stale = @()
    $stale += Get-ChildItem "$profileDir\deps" -File -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match $hashRe -and -not $live.Contains($Matches[1]) }
    # .fingerprint is left alone: it is tiny, and for bin targets its dir hash
    # differs from the one cargo reports, so pruning it forces rebuilds.
    $stale += Get-ChildItem "$profileDir\build" -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match $hashRe -and -not $live.Contains($Matches[1]) }
    foreach ($item in $stale) {
        if ($item.PSIsContainer) { $freed += (Get-ChildItem $item.FullName -Recurse -File -Force | Measure-Object Length -Sum).Sum }
        else { $freed += $item.Length }
        if ($DryRun) { Write-Host "would delete $($item.FullName)"; continue }
        Remove-Item $item.FullName -Recurse -Force -ErrorAction SilentlyContinue
    }

    # Incremental caches: keep the 3 newest dirs per crate (build, test and
    # clippy each have their own) and only the newest session inside each.
    $inc = "$profileDir\incremental"
    if (Test-Path $inc) {
        $groups = Get-ChildItem $inc -Directory | Group-Object { $_.Name -replace '-[^-]+$', '' }
        foreach ($g in $groups) {
            $sorted = $g.Group | Sort-Object LastWriteTime -Descending
            $drop = @($sorted | Select-Object -Skip 3)
            foreach ($d in ($sorted | Select-Object -First 3)) {
                $drop += Get-ChildItem $d.FullName -Directory | Sort-Object LastWriteTime -Descending | Select-Object -Skip 1
            }
            foreach ($d in $drop) {
                $freed += (Get-ChildItem $d.FullName -Recurse -File -Force | Measure-Object Length -Sum).Sum
                if ($DryRun) { Write-Host "would delete $($d.FullName)"; continue }
                Remove-Item $d.FullName -Recurse -Force -ErrorAction SilentlyContinue
                Remove-Item "$($d.FullName).lock" -Force -ErrorAction SilentlyContinue
            }
        }
    }
    return $freed
}

$live = Get-LiveHashes @('build', '--workspace', '--all-targets')
foreach ($h in (Get-LiveHashes @('test', '--workspace', '--no-run'))) { [void]$live.Add($h) }
foreach ($h in (Get-LiveHashes @('clippy', '--workspace', '--all-targets', '--', '-D', 'warnings'))) { [void]$live.Add($h) }
$freed = Remove-Stale "$targetDir\debug" $live

if ($Release -and (Test-Path "$targetDir\release")) {
    $liveRel = Get-LiveHashes @('build', '--workspace', '--release')
    $freed += Remove-Stale "$targetDir\release" $liveRel
}

$size = (Get-ChildItem "$targetDir" -Recurse -File -Force -ErrorAction SilentlyContinue | Measure-Object Length -Sum).Sum
"Freed {0:N2} GB; {1} is now {2:N2} GB" -f ($freed / 1GB), $targetDir, ($size / 1GB)
