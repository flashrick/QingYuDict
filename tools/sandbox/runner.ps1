# 在沙盒里运行:造回主机的盘符,依次运行 job.json 里的测试程序,结果写回 target\sandbox\。
# 由 run-ui-tests.ps1 调用,不单独使用。
param([Parameter(Mandatory = $true)][string]$Job)

$ErrorActionPreference = 'Stop'
$spec = Get-Content $Job -Raw -Encoding UTF8 | ConvertFrom-Json
$results = @()
$err = $null
# 结果写到 job.json 所在的目录(沙盒里的映射路径,subst 失败时也能写);
# job.json 里其他的路径是主机上的路径,盘符造好之后才能用
$work = Split-Path -Parent $Job
try {
    foreach ($s in $spec.substs) {
        & subst.exe "$($s.drive):" $s.folder
        if ($LASTEXITCODE -ne 0) { throw "subst $($s.drive): $($s.folder) 失败" }
    }
    if (-not (Test-Path $spec.dicts)) { throw "沙盒里看不到测试词典目录:$($spec.dicts)" }
    # 干净的沙盒里没有 VC++ 运行库:主机脚本把它们复制到了 dlls\,加进 PATH
    $env:PATH = (Join-Path $work 'dlls') + ';' + $env:PATH
    $env:QINGYU_TEST_DICTS = $spec.dicts
    if ($spec.webview) { $env:WEBVIEW2_BROWSER_EXECUTABLE_FOLDER = $spec.webview }
    $env:RUST_BACKTRACE = '1'
    # 保留测试实例的临时目录(配置、app.log),放在 target\sandbox\tmp\ 里带回主机
    if ($spec.keepTmp) {
        $env:QY_TEST_TMP = Join-Path $work 'tmp'
        $env:QY_KEEP_TMP = '1'
    }
    foreach ($t in $spec.tests) {
        $log = Join-Path $work "logs\$($t.name).txt"
        $args_ = @('--ignored', '--test-threads=1')
        if ($spec.filter) { $args_ = @($spec.filter) + $args_ }
        $start = Get-Date
        # 测试程序把 stdout 和 stderr 都写进日志;cmd 负责重定向,避免 PowerShell 5.1 把 stderr 包成错误记录
        & cmd.exe /s /c "`"`"$($t.exe)`" $($args_ -join ' ') > `"$log`" 2>&1`""
        $code = $LASTEXITCODE
        $line = (Select-String -Path $log -Pattern '^test result:' -Encoding UTF8 | Select-Object -Last 1).Line
        if (-not $line) { $line = "没有 test result 行(退出码 $code)" }
        $r = [pscustomobject]@{ name = $t.name; exit = $code; line = $line; seconds = [int]((Get-Date) - $start).TotalSeconds }
        $results += $r
        Set-Content -Path (Join-Path $work "logs\$($t.name).result") -Value "$($t.name): $line" -Encoding UTF8
    }
}
catch {
    $err = "$_"
}
finally {
    $out = [pscustomobject]@{ results = $results; error = $err }
    [System.IO.File]::WriteAllText((Join-Path $work 'done.json'), ($out | ConvertTo-Json -Depth 4), (New-Object System.Text.UTF8Encoding $false))
}
