<#
.SYNOPSIS
    在 Windows 沙盒里运行第 2 层检查(会启动程序窗口的 *_ui 测试),不打扰主机桌面。

.DESCRIPTION
    1. 在主机上编译测试程序(cargo test --no-run),得到各个 *_ui 测试的 exe。
    2. 启动一个沙盒:仓库只读映射、target 可写映射、测试词典只读映射、cargo 缓存只读映射。
       沙盒里用 subst 造出 E:、D: 两个盘符,让编译时写死的路径原样可用。
    3. 打开沙盒窗口(最小化;没有用户会话就不能运行有界面的程序),在里面运行 runner.ps1。
    4. 等结果写回 target\sandbox\,打印汇总,关掉沙盒。

    报告、截图照常写到 target\qy-itest\<阶段>\(与在主机上运行时相同的位置)。

.PARAMETER Tests
    要跑的测试目标,如 stage4_ui、tabstrip_ui;多个用逗号分开(stage7_ui,stage8_ui)。不给时跑全部 *_ui。

.PARAMETER Filter
    传给测试程序的名称过滤(如 stage9_history_vocab)。只在 Tests 只有一个时有意义。

.PARAMETER Network
    给沙盒开网络(默认关)。只在需要真实联网时用,比如录 README 的演示动画;普通检查不要开。

.PARAMETER Release
    用 release 编译。默认 debug(与在主机上运行 cargo test 时相同)。

.PARAMETER Keep
    跑完不关沙盒(方便进去看)。

.PARAMETER ShowWindow
    沙盒窗口正常显示,不最小化(排查问题用)。

.PARAMETER Gpu
    让沙盒使用主机显卡(虚拟 GPU)。默认不用、改用软件渲染:用虚拟 GPU 时,
    stage4_ui 渲染真实词典页面会让沙盒虚拟机意外退出(0x80370106,2026-11-19 两次复现)。

.PARAMETER MemoryMB
    沙盒的内存,默认 8192。默认的 4 GB 在给真实词典建索引时不够,虚拟机会意外退出。

.PARAMETER TimeoutMinutes
    整轮最多等多久,默认 60 分钟。

.EXAMPLE
    powershell -ExecutionPolicy Bypass -File tools\sandbox\run-ui-tests.ps1 -Tests tabstrip_ui
#>
param(
    [string[]]$Tests = @(),
    [string]$Filter = '',
    [switch]$Release,
    [switch]$Keep,
    [switch]$ShowWindow,
    [switch]$Gpu,
    [switch]$Network,
    [switch]$KeepTmp,
    [int]$TimeoutMinutes = 60,
    [int]$MemoryMB = 8192
)

$ErrorActionPreference = 'Stop'
# powershell -File 不会把 "a,b" 解析成数组:这里自己拆开
$Tests = @($Tests | ForEach-Object { $_ -split ',' } | ForEach-Object { $_.Trim() } | Where-Object { $_ })
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
# 构建目录按 cargo 的配置来(现在是主项目根目录的 build\,所有 worktree 共用)
$meta = & cmd.exe /c "cargo metadata --format-version 1 --no-deps 2>nul"
if ($LASTEXITCODE -ne 0) { Write-Host '错误:cargo metadata 失败。' -ForegroundColor Red; exit 2 }
$target = ($meta | ConvertFrom-Json).target_directory
$work = Join-Path $target 'sandbox'
$dicts = if ($env:QINGYU_TEST_DICTS) { $env:QINGYU_TEST_DICTS } else { 'D:\Program Files\pack_en\content' }
$registry = Join-Path $env:USERPROFILE '.cargo\registry\src'

function Fail($msg) { Write-Host "错误:$msg" -ForegroundColor Red; exit 2 }

# 在一个单独的、看不见的桌面(同一个窗口站里的 qy-sandbox)上启动程序。
# 沙盒窗口由 wsb connect 直接启动,继承这个桌面,所以不会出现在用户的屏幕上。
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class QyHiddenDesktop {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct STARTUPINFO {
        public int cb; public string lpReserved; public string lpDesktop; public string lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2; public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct PROCESS_INFORMATION { public IntPtr hProcess, hThread; public int dwProcessId, dwThreadId; }
    [DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr CreateDesktop(string name, IntPtr device, IntPtr mode, int flags, uint access, IntPtr sa);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool CreateProcess(string app, string cmd, IntPtr pa, IntPtr ta, bool inherit, uint flags,
        IntPtr env, string dir, ref STARTUPINFO si, out PROCESS_INFORMATION pi);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    static IntPtr desk;
    public static int Start(string cmdline) {
        // 句柄一直开着(到本脚本退出);桌面在上面还有程序时一直存在
        if (desk == IntPtr.Zero) desk = CreateDesktop("qy-sandbox", IntPtr.Zero, IntPtr.Zero, 0, 0x10000000, IntPtr.Zero);
        if (desk == IntPtr.Zero) return Marshal.GetLastWin32Error();
        var si = new STARTUPINFO(); si.cb = Marshal.SizeOf(si); si.lpDesktop = "WinSta0\\qy-sandbox";
        PROCESS_INFORMATION pi;
        // CREATE_NO_WINDOW:wsb 是控制台程序,不要另开控制台窗口
        if (!CreateProcess(null, cmdline, IntPtr.Zero, IntPtr.Zero, false, 0x08000000, IntPtr.Zero, null, ref si, out pi))
            return Marshal.GetLastWin32Error();
        CloseHandle(pi.hThread); CloseHandle(pi.hProcess);
        return 0;
    }
}
'@
function Start-OnHiddenDesktop([string]$cmdline) {
    $e = [QyHiddenDesktop]::Start($cmdline)
    if ($e -ne 0) { Fail "没能在看不见的桌面上打开沙盒窗口(错误 $e)。可以加 -ShowWindow 改为正常显示。" }
}

# 沙盒里只有 C:,主机的路径按"盘符\其余部分"放到 C:\qy-map\ 下,再用 subst 造回盘符
function Map-Path([string]$p) {
    $q = [System.IO.Path]::GetFullPath($p)
    $drive = $q.Substring(0, 1).ToUpper()
    if ($drive -eq 'C') { return $q }  # C: 上的路径原样映射
    return "C:\qy-map\$drive" + $q.Substring(2)
}

if (-not (Get-Command wsb -ErrorAction SilentlyContinue)) { Fail '找不到 wsb 命令。需要 Store 版的 Windows 沙盒(Windows 11 24H2 起)。' }
if (-not (Test-Path $dicts)) { Fail "测试词典目录不存在:$dicts" }
$running = (wsb list --raw | ConvertFrom-Json).WindowsSandboxEnvironments
if ($running.Count -gt 0) { Fail "已经有一个沙盒在运行(编号 $($running[0].Id))。沙盒一次只能开一个,请先关掉它。" }

# ---------- 1. 编译 ----------
Write-Host '编译测试程序…'
$cargoArgs = @('test', '-p', 'app', '--no-run', '--message-format=json')
if ($Release) { $cargoArgs += '--release' }
# 由 cmd 丢掉 stderr(进度信息):PowerShell 5.1 会把原生程序的 stderr 当成错误
$lines = & cmd.exe /c "cargo $($cargoArgs -join ' ') 2>nul"
if ($LASTEXITCODE -ne 0) { Fail 'cargo test --no-run 失败。先在主机上运行 cargo build 看错误。' }
$exes = @{}
foreach ($l in $lines) {
    if (-not $l.StartsWith('{')) { continue }
    $m = $l | ConvertFrom-Json
    if ($m.reason -eq 'compiler-artifact' -and $m.executable -and $m.target.kind -contains 'test' -and ($m.target.name -like '*_ui' -or $m.target.name -like '*_sandbox')) {
        $exes[$m.target.name] = $m.executable
    }
}
if ($Tests.Count -eq 0) { $Tests = $exes.Keys | Sort-Object }
$job = @()
foreach ($t in $Tests) {
    if (-not $exes.ContainsKey($t)) { Fail "没有这个测试目标:$t(可用的:$(($exes.Keys | Sort-Object) -join '、'))" }
    $job += [pscustomobject]@{ name = $t; exe = $exes[$t] }
}

# ---------- 2. 准备工作目录 ----------
if (Test-Path $work) { Get-ChildItem $work | Remove-Item -Recurse -Force }
New-Item -ItemType Directory -Force (Join-Path $work 'logs') | Out-Null
New-Item -ItemType Directory -Force (Join-Path $work 'dlls') | Out-Null
# 干净的沙盒里没有 VC++ 运行库
foreach ($d in 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll') {
    $src = Join-Path $env:WINDIR "System32\$d"
    if (Test-Path $src) { Copy-Item $src (Join-Path $work 'dlls') }
}
# 2026-12 起沙盒的系统里没有 WebView2 运行时:把主机上最新的一份只读映射进去,用环境变量指给程序
$webview = Get-ChildItem 'C:\Program Files (x86)\Microsoft\EdgeWebView\Application' -Directory -ErrorAction SilentlyContinue |
    Where-Object { Test-Path (Join-Path $_.FullName 'msedgewebview2.exe') } |
    Sort-Object { [version]$_.Name } -Descending | Select-Object -First 1 -ExpandProperty FullName
if (-not $webview) { Write-Host '主机上找不到 WebView2 运行时,沙盒里用它自带的(可能没有)。' -ForegroundColor Yellow }
$spec = [pscustomobject]@{
    webview = $(if ($webview) { 'C:\qy-webview' } else { '' })
    tests  = $job
    filter = $Filter
    substs = @(
        @($repo.Substring(0, 1).ToUpper(), $dicts.Substring(0, 1).ToUpper()) | Where-Object { $_ -ne 'C' } | Sort-Object -Unique |
            ForEach-Object { [pscustomobject]@{ drive = $_; folder = "C:\qy-map\$_" } }
    )
    dicts  = $dicts
    work   = $work
    keepTmp = [bool]$KeepTmp
}
[System.IO.File]::WriteAllText((Join-Path $work 'job.json'), ($spec | ConvertTo-Json -Depth 5), (New-Object System.Text.UTF8Encoding $false))

# ---------- 3. 启动沙盒 ----------
function Folder($host_, $ro) {
    "    <MappedFolder><HostFolder>$host_</HostFolder><SandboxFolder>$(Map-Path $host_)</SandboxFolder><ReadOnly>$ro</ReadOnly></MappedFolder>"
}
$folders = @(
    (Folder $repo 'true'),
    (Folder $target 'false'),
    (Folder $dicts 'true')
)
if (Test-Path $registry) { $folders += (Folder $registry 'true') }  # gpui 的 debug 编译在运行时读着色器源文件
if ($webview) {
    $folders += "    <MappedFolder><HostFolder>$webview</HostFolder><SandboxFolder>C:\qy-webview</SandboxFolder><ReadOnly>true</ReadOnly></MappedFolder>"
}
$cfg = @"
<Configuration>
  <MemoryInMB>$MemoryMB</MemoryInMB>
  <vGPU>$(if ($Gpu) { 'Default' } else { 'Disable' })</vGPU>
  <Networking>$(if ($Network) { 'Default' } else { 'Disable' })</Networking>
  <ClipboardRedirection>Disable</ClipboardRedirection>
  <AudioInput>Disable</AudioInput>
  <VideoInput>Disable</VideoInput>
  <PrinterRedirection>Disable</PrinterRedirection>
  <MappedFolders>
$($folders -join "`n")
  </MappedFolders>
</Configuration>
"@
Write-Host '启动沙盒…'
$id = (wsb start --raw -c $cfg | ConvertFrom-Json).Id
if (-not $id) { Fail '沙盒没有启动。' }
$started = Get-Date
try {
    # 没有用户会话就不能运行有界面的程序:要打开沙盒窗口(wsb connect)。
    # 默认把它开在一个看不见的桌面上:窗口不出现在用户的屏幕上,也不抢焦点
    if ($ShowWindow) { Start-Process wsb -ArgumentList @('connect', '--id', $id) }
    else { Start-OnHiddenDesktop "`"$((Get-Command wsb).Source)`" connect --id $id" }
    $ok = $false
    for ($i = 0; $i -lt 60 -and -not $ok; $i++) {
        Start-Sleep -Seconds 2
        & cmd.exe /c "wsb exec --id $id -r ExistingLogin -c `"cmd.exe /c exit 0`" --raw >nul 2>nul"
        $ok = ($LASTEXITCODE -eq 0)
    }
    if (-not $ok) { Fail '2 分钟内沙盒里没有可用的用户会话。' }
    # 2026-12 起沙盒里的系统默认开着"智能应用控制",没签名的测试程序被拦("blocked by your organization's
    # Device Guard policy")。只在这个用完即弃的沙盒里关掉它(注册表 + citool 立即生效),不碰主机
    & cmd.exe /c "wsb exec --id $id -r System -c `"cmd.exe /c reg add HKLM\SYSTEM\CurrentControlSet\Control\CI\Policy /v VerifiedAndReputablePolicyState /t REG_DWORD /d 0 /f && citool.exe --refresh`" --raw >nul 2>nul"
    if ($LASTEXITCODE -ne 0) { Fail "没能在沙盒里关掉智能应用控制(退出码 $LASTEXITCODE)。" }

    $runner = (Map-Path (Join-Path $PSScriptRoot 'runner.ps1'))
    $workIn = Map-Path $work
    Write-Host "在沙盒里运行 $($job.name -join '、')…"
    # wsb exec 要等命令结束才返回,所以放到后台;前台每几秒看一次进度,并确认沙盒还活着
    $exec = Start-Job -ScriptBlock {
        param($id, $runner, $workIn)
        $o = & cmd.exe /c "wsb exec --id $id -r ExistingLogin -c `"powershell.exe -NoProfile -ExecutionPolicy Bypass -File $runner -Job $workIn\job.json`" --raw 2>&1"
        [pscustomobject]@{ code = $LASTEXITCODE; output = ($o -join "`n") }
    } -ArgumentList $id, $runner, $workIn

    $done = Join-Path $work 'done.json'
    $deadline = $started.AddMinutes($TimeoutMinutes)
    $shown = @{}
    while (-not (Test-Path $done)) {
        Get-ChildItem (Join-Path $work 'logs') -Filter '*.result' -ErrorAction SilentlyContinue | ForEach-Object {
            if (-not $shown[$_.Name]) { $shown[$_.Name] = $true; Write-Host ("  " + (Get-Content $_.FullName -Raw -Encoding UTF8).TrimEnd()) }
        }
        if ($exec.State -ne 'Running') {
            Start-Sleep -Seconds 2  # done.json 可能刚好在写
            if (Test-Path $done) { break }
            $r = Receive-Job $exec
            Fail "沙盒里的命令结束了,但没有写出结果(wsb 退出码 $($r.code)):$($r.output)"
        }
        $alive = (wsb list --raw | ConvertFrom-Json).WindowsSandboxEnvironments | Where-Object { $_.Id -eq $id }
        if (-not $alive) { Fail '沙盒意外退出了(可能是内存不够,试试加大 -MemoryMB)。' }
        if ((Get-Date) -gt $deadline) { Fail "$TimeoutMinutes 分钟内没有跑完。日志在 $work\logs\。" }
        Start-Sleep -Seconds 5
    }
    Get-ChildItem (Join-Path $work 'logs') -Filter '*.result' -ErrorAction SilentlyContinue | ForEach-Object {
        if (-not $shown[$_.Name]) { Write-Host ("  " + (Get-Content $_.FullName -Raw -Encoding UTF8).TrimEnd()) }
    }
    $summary = Get-Content $done -Raw -Encoding UTF8 | ConvertFrom-Json
    Write-Host ''
    Write-Host "用时 $([int]((Get-Date) - $started).TotalMinutes) 分钟。"
    foreach ($r in $summary.results) {
        $color = if ($r.exit -eq 0) { 'Green' } else { 'Red' }
        Write-Host ("{0,-14} {1}" -f $r.name, $r.line) -ForegroundColor $color
    }
    Write-Host "每个测试的完整输出:$work\logs\;报告和截图:$target\qy-itest\"
    if ($summary.error) { Write-Host "沙盒里的错误:$($summary.error)" -ForegroundColor Red }
    $failed = @($summary.results | Where-Object { $_.exit -ne 0 }).Count
    if ($summary.error -or $failed -gt 0) { $code = 1 } else { $code = 0 }
}
finally {
    if ($exec) { Remove-Job $exec -Force -ErrorAction SilentlyContinue }
    if ($Keep) { Write-Host "沙盒没有关(编号 $id)。用完运行:wsb stop --id $id" }
    else { & cmd.exe /c "wsb stop --id $id >nul 2>nul" }
}
exit $code
