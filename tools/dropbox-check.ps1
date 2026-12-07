# 第 11 阶段的小验证 X1 ~ X3(架构文档 12.21):用真实的 Dropbox 账户检查授权和几个接口的行为。
#
#   powershell -File tools\dropbox-check.ps1
#
# 会打开浏览器里的 Dropbox 授权页;点"允许"后把网页上的授权码粘贴回来。
# 只在应用文件夹(/应用/QingYuDict)里建一个 x-check 目录试写,结束时删掉,并撤销这次的授权。
# 输出里不含令牌和授权码,可以整段贴回给开发方。
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Net.Http
$appKey = 'ip5j0igtijtxtl5'
$client = New-Object System.Net.Http.HttpClient
$client.Timeout = [TimeSpan]::FromSeconds(60)

function ConvertTo-B64Url([byte[]]$b) { [Convert]::ToBase64String($b).TrimEnd('=').Replace('+', '-').Replace('/', '_') }
function Out-Line([string]$s) { Write-Host $s }

function Invoke-Form([string]$url, [hashtable]$form) {
    $pairs = New-Object 'System.Collections.Generic.List[System.Collections.Generic.KeyValuePair[string,string]]'
    foreach ($k in $form.Keys) { $pairs.Add((New-Object 'System.Collections.Generic.KeyValuePair[string,string]' $k, $form[$k])) }
    $content = New-Object System.Net.Http.FormUrlEncodedContent (, $pairs)
    $r = $client.PostAsync($url, $content).Result
    [pscustomobject]@{ Status = [int]$r.StatusCode; Body = $r.Content.ReadAsStringAsync().Result; Headers = $r.Headers }
}

function Invoke-Rpc([string]$url, [string]$token, $body) {
    $req = New-Object System.Net.Http.HttpRequestMessage 'POST', $url
    if ($token) { $req.Headers.Add('Authorization', "Bearer $token") }
    if ($null -ne $body) {
        $req.Content = New-Object System.Net.Http.StringContent ($body | ConvertTo-Json -Compress -Depth 5), ([Text.Encoding]::UTF8), 'application/json'
    }
    $r = $client.SendAsync($req).Result
    [pscustomobject]@{ Status = [int]$r.StatusCode; Body = $r.Content.ReadAsStringAsync().Result; Headers = $r.Headers }
}

function Invoke-Upload([string]$token, $arg, [byte[]]$data) {
    $req = New-Object System.Net.Http.HttpRequestMessage 'POST', 'https://content.dropboxapi.com/2/files/upload'
    $req.Headers.Add('Authorization', "Bearer $token")
    $req.Headers.Add('Dropbox-API-Arg', ($arg | ConvertTo-Json -Compress -Depth 5))
    $req.Content = New-Object System.Net.Http.ByteArrayContent (, $data)
    $req.Content.Headers.ContentType = 'application/octet-stream'
    $r = $client.SendAsync($req).Result
    [pscustomobject]@{ Status = [int]$r.StatusCode; Body = $r.Content.ReadAsStringAsync().Result }
}

function Get-Summary([string]$body) { if ($body.Length -gt 300) { $body.Substring(0, 300) + '…' } else { $body } }

# ---- X1:授权 ----
$rng = [Security.Cryptography.RandomNumberGenerator]::Create()
$bytes = New-Object byte[] 32; $rng.GetBytes($bytes)
$verifier = ConvertTo-B64Url $bytes
$challenge = ConvertTo-B64Url ([Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::ASCII.GetBytes($verifier)))
$authUrl = "https://www.dropbox.com/oauth2/authorize?client_id=$appKey&response_type=code&code_challenge=$challenge&code_challenge_method=S256&token_access_type=offline"
Out-Line '浏览器里会打开 Dropbox 的授权页。登录后点"允许",把网页上显示的授权码复制下来。'
Out-Line "(浏览器没打开时手动打开这个地址:$authUrl)"
Start-Process $authUrl
$shownAt = Get-Date
$code = (Read-Host '粘贴授权码后按回车').Trim()
$waited = [int]((Get-Date) - $shownAt).TotalSeconds

Out-Line ''
Out-Line '==== 结果(可以整段贴回) ===='
Out-Line "X1 授权码长度 $($code.Length),从打开授权页到粘贴用了 $waited 秒"
$tok = Invoke-Form 'https://api.dropboxapi.com/oauth2/token' @{ grant_type = 'authorization_code'; code = $code; code_verifier = $verifier; client_id = $appKey }
Out-Line "X1 换令牌(不带 redirect_uri):HTTP $($tok.Status)"
if ($tok.Status -ne 200) { Out-Line "    回复:$(Get-Summary $tok.Body)"; exit 1 }
$t = $tok.Body | ConvertFrom-Json
Out-Line "    字段:$((($t.PSObject.Properties.Name | Sort-Object) -join ', '))"
Out-Line "    expires_in = $($t.expires_in),token_type = $($t.token_type),有 refresh_token:$([bool]$t.refresh_token)"
Out-Line "    scope = $($t.scope)"
$access = $t.access_token

$again = Invoke-Form 'https://api.dropboxapi.com/oauth2/token' @{ grant_type = 'authorization_code'; code = $code; code_verifier = $verifier; client_id = $appKey }
Out-Line "X1 用过的授权码再换一次:HTTP $($again.Status) $(Get-Summary $again.Body)"
$wrong = Invoke-Form 'https://api.dropboxapi.com/oauth2/token' @{ grant_type = 'authorization_code'; code = 'not-a-real-code'; code_verifier = $verifier; client_id = $appKey }
Out-Line "X1 错的授权码:HTTP $($wrong.Status) $(Get-Summary $wrong.Body)"
$ref = Invoke-Form 'https://api.dropboxapi.com/oauth2/token' @{ grant_type = 'refresh_token'; refresh_token = $t.refresh_token; client_id = $appKey }
Out-Line "X1 刷新令牌(不带 redirect_uri):HTTP $($ref.Status)"
if ($ref.Status -eq 200) { $access = ($ref.Body | ConvertFrom-Json).access_token }

$acc = Invoke-Rpc 'https://api.dropboxapi.com/2/users/get_current_account' $access $null
$accOk = $acc.Status -eq 200
Out-Line "    get_current_account:HTTP $($acc.Status),有 account_id:$($accOk -and [bool]($acc.Body | ConvertFrom-Json).account_id)"
$date = $acc.Headers.Date
if ($date) { Out-Line "    Date 头与本机时间相差 $([int]((Get-Date).ToUniversalTime() - $date.UtcDateTime).TotalSeconds) 秒" }

# ---- X2:列目录与长轮询 ----
$list = Invoke-Rpc 'https://api.dropboxapi.com/2/files/list_folder' $access @{ path = ''; recursive = $true }
Out-Line "X2 list_folder(path 为空字符串,递归):HTTP $($list.Status)"
if ($list.Status -ne 200) { Out-Line "    回复:$(Get-Summary $list.Body)" }
else {
    $l = $list.Body | ConvertFrom-Json
    Out-Line "    条目 $(@($l.entries).Count) 个,has_more = $($l.has_more)"
    $lp = Invoke-Rpc 'https://notify.dropboxapi.com/2/files/list_folder/longpoll' $null @{ cursor = $l.cursor; timeout = 30 }
    Out-Line "X2 longpoll(timeout 30,不带令牌):HTTP $($lp.Status) $(Get-Summary $lp.Body)"
}

# ---- X3:strict_conflict ----
$path = '/x-check/a.txt'
$data = [Text.Encoding]::UTF8.GetBytes('hello')
$u1 = Invoke-Upload $access @{ path = $path; mode = 'add'; autorename = $false; mute = $true; strict_conflict = $true } $data
Out-Line "X3 新建文件(mode add):HTTP $($u1.Status)"
if ($u1.Status -eq 200) {
    # rev 本身不是机密,打印前 12 个字符用来比较
    function Get-Rev($r) { if ($r.Status -eq 200) { ($r.Body | ConvertFrom-Json).rev } else { '' } }
    function Short([string]$s) { if ($s.Length -gt 12) { $s.Substring(0, 12) } else { $s } }
    $rev1 = Get-Rev $u1
    Out-Line "    rev1 = $(Short $rev1)"
    $u2 = Invoke-Upload $access @{ path = $path; mode = @{ '.tag' = 'update'; update = $rev1 }; autorename = $false; mute = $true; strict_conflict = $true } $data
    $rev2 = Get-Rev $u2
    Out-Line "X3 同样的内容按 rev1 更新:HTTP $($u2.Status),rev2 = $(Short $rev2)(与 rev1 相同:$($rev2 -eq $rev1))"
    $u3 = Invoke-Upload $access @{ path = $path; mode = @{ '.tag' = 'update'; update = $rev2 }; autorename = $false; mute = $true; strict_conflict = $true } ([Text.Encoding]::UTF8.GetBytes('hello2'))
    $rev3 = Get-Rev $u3
    Out-Line "X3 不同内容按当前的 rev2 更新:HTTP $($u3.Status),rev3 = $(Short $rev3)"
    # 关键的一项:用已经过时、但格式正确的 rev(rev2)再写,应当 409 path/conflict
    $u4 = Invoke-Upload $access @{ path = $path; mode = @{ '.tag' = 'update'; update = $rev2 }; autorename = $false; mute = $true; strict_conflict = $true } ([Text.Encoding]::UTF8.GetBytes('hello3'))
    Out-Line "X3 用过时的 rev2 写不同内容:HTTP $($u4.Status) $(Get-Summary $u4.Body)"
    # 内容与服务器上相同、rev 过时:strict_conflict 时也应当冲突
    $u5 = Invoke-Upload $access @{ path = $path; mode = @{ '.tag' = 'update'; update = $rev2 }; autorename = $false; mute = $true; strict_conflict = $true } ([Text.Encoding]::UTF8.GetBytes('hello2'))
    Out-Line "X3 用过时的 rev2 写相同内容:HTTP $($u5.Status) $(Get-Summary $u5.Body)"
    # mode add 写已经存在的文件
    $u6 = Invoke-Upload $access @{ path = $path; mode = 'add'; autorename = $false; mute = $true; strict_conflict = $true } ([Text.Encoding]::UTF8.GetBytes('hello4'))
    Out-Line "X3 mode add 写已存在的文件:HTTP $($u6.Status) $(Get-Summary $u6.Body)"
}
$del = Invoke-Rpc 'https://api.dropboxapi.com/2/files/delete_v2' $access @{ path = '/x-check' }
Out-Line "    清理 /x-check:HTTP $($del.Status)"

$rv = Invoke-Rpc 'https://api.dropboxapi.com/2/auth/token/revoke' $access $null
Out-Line "    撤销这次的授权:HTTP $($rv.Status)"
Out-Line '==== 结束 ===='
