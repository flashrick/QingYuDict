# 打包发布用的 zip(自动更新验收 R-01 ~ R-04)。本机和 GitHub Actions 工作流用同一个脚本;
# 这个脚本只打包,不碰 GitHub。发布由 .github/workflows/release.yml 在推送 v* tag 时完成。
#
#   powershell -File tools\release.ps1            # 编译 release 并打包
#   powershell -File tools\release.ps1 -NoBuild   # 用已有的 target\release\qingyu.exe
#   powershell -File tools\release.ps1 -Prune     # 打包后执行 prune-target.ps1 -Release(本机用)
#
# 产物:target\dist\QingYuDict-v<版本>-win-x64.zip 和同名的 .sha256。
# 在 GitHub Actions 里运行时把 tag、zip、sha256 写进 $env:GITHUB_OUTPUT。
param([switch]$NoBuild, [switch]$Prune)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Fail([string]$msg) { Write-Host "release: $msg" -ForegroundColor Red; exit 1 }

# ---- 版本:根 Cargo.toml 的 [workspace.package] ----
$toml = Get-Content -Raw -Encoding UTF8 (Join-Path $root 'Cargo.toml')
$m = [regex]::Match($toml, '(?ms)^\[workspace\.package\].*?^version\s*=\s*"(\d+\.\d+\.\d+)"')
if (-not $m.Success) { Fail '读不出 [workspace.package] 的 version' }
$version = $m.Groups[1].Value
$tag = "v$version"
$name = "QingYuDict-$tag-win-x64"
Write-Host "release: 版本 $version"

# ---- 编译(R-02:与 prune-target.ps1 -Release 同一条命令,不设 RUSTFLAGS) ----
if (-not $NoBuild) {
    $ErrorActionPreference = 'Continue'
    & cargo build --release --workspace
    $code = $LASTEXITCODE
    $ErrorActionPreference = 'Stop'
    if ($code -ne 0) { Fail 'cargo build --release 失败' }
}
$exe = Join-Path $root 'target\release\qingyu.exe'
if (-not (Test-Path $exe)) { Fail "没有 $exe" }

# ---- 打包前检查(R-03) ----
$fv = (Get-Item $exe).VersionInfo
$fileVersion = '{0}.{1}.{2}' -f $fv.FileMajorPart, $fv.FileMinorPart, $fv.FileBuildPart
if ($fileVersion -ne $version) { Fail "qingyu.exe 的文件版本是 $fileVersion,不是 $version" }

$bytes = [System.IO.File]::ReadAllBytes($exe)
$text = [System.Text.Encoding]::ASCII.GetString($bytes)
if ($text.Contains('QINGYU_UPDATE_TEST_')) { Fail 'qingyu.exe 里有测试钩子(QINGYU_UPDATE_TEST_)' }

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$dumpbin = $null
if (Test-Path $vswhere) {
    $dumpbin = & $vswhere -latest -products * -find 'VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
}
if ($dumpbin) {
    $deps = & $dumpbin /dependents $exe | Out-String
    foreach ($dll in 'VCRUNTIME140.dll', 'VCRUNTIME140_1.dll', 'MSVCP140.dll') {
        if ($deps -match [regex]::Escape($dll)) { Fail "qingyu.exe 依赖 $dll(VC++ 运行库应当静态链接,见 crates\app\build.rs)" }
    }
    Write-Host 'release: 导入表里没有 VC++ 运行库'
} else {
    Write-Host 'release: 警告:找不到 dumpbin,跳过导入表检查' -ForegroundColor Yellow
}

# ---- 打包(R-04):条目全在根目录,用 .NET 的 ZipArchive 逐个写(不用 Compress-Archive) ----
$dist = Join-Path $root 'target\dist'
New-Item -ItemType Directory -Force $dist | Out-Null
$zip = Join-Path $dist "$name.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }

$files = [ordered]@{
    'qingyu.exe'       = $exe
    'README.txt'       = Join-Path $root 'tools\release\README.txt'
    'LICENSE.txt'      = Join-Path $root 'LICENSE'
    'OFL-Inter.txt'    = Join-Path $root 'crates\render\fonts\OFL-Inter.txt'
    'OFL-Nunito.txt'   = Join-Path $root 'crates\render\fonts\OFL-Nunito.txt'
}
# Chrome 扩展(第 15 阶段):放在 chrome-extension\ 子文件夹里,用户在 Chrome 里"加载已解压的扩展程序"选它。
# 测试和开发用的文件不打包。这是 zip 里唯一的子文件夹(R-04 原来要求条目全在根目录;更新程序本来就支持子文件夹)。
$extRoot = Join-Path $root 'chrome-extension'
foreach ($f in Get-ChildItem -Path $extRoot -Recurse -File) {
    $rel = $f.FullName.Substring($extRoot.Length + 1).Replace([char]92, [char]47)
    if ($rel -like 'tests/*' -or $rel -eq 'package.json' -or $rel -eq 'README.md') { continue }
    $files["chrome-extension/$rel"] = $f.FullName
}
$notices = Join-Path $dist 'THIRD-PARTY-NOTICES.txt'
if (Test-Path $notices) { $files['THIRD-PARTY-NOTICES.txt'] = $notices }
else { Write-Host 'release: 没有 target\dist\THIRD-PARTY-NOTICES.txt(工作流里由 cargo about 生成),不打包' -ForegroundColor Yellow }

Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [System.IO.Compression.ZipFile]::Open($zip, [System.IO.Compression.ZipArchiveMode]::Create)
try {
    foreach ($entry in $files.Keys) {
        $src = $files[$entry]
        if (-not (Test-Path $src)) { Fail "缺少 $src" }
        [void][System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $src, $entry, [System.IO.Compression.CompressionLevel]::Optimal)
    }
} finally { $archive.Dispose() }

$sha = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
Set-Content -Encoding ASCII -Path "$zip.sha256" -Value "$sha  $name.zip"
$size = (Get-Item $zip).Length
Write-Host "release: $zip"
Write-Host "release: $size 字节,SHA-256 $sha"

if ($env:GITHUB_OUTPUT) {
    Add-Content -Encoding UTF8 -Path $env:GITHUB_OUTPUT -Value "tag=$tag"
    Add-Content -Encoding UTF8 -Path $env:GITHUB_OUTPUT -Value "zip=$zip"
    Add-Content -Encoding UTF8 -Path $env:GITHUB_OUTPUT -Value "sha256=$sha"
}

if ($Prune) { & powershell -NoProfile -File (Join-Path $PSScriptRoot 'prune-target.ps1') -Release }
