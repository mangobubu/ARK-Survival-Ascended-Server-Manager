#Requires -Version 5.1
[CmdletBinding(DefaultParameterSetName='Capture')]
param(
    [Parameter(Mandatory, ParameterSetName='Capture')] [string]$InstallPath,
    [Parameter(ParameterSetName='Capture')] [ValidateRange(5, 600)] [int]$Seconds = 90,
    [Parameter(Mandatory, ParameterSetName='Read')] [string]$TracePath,
    [Parameter(Mandatory, ParameterSetName='Read')] [int[]]$GameProcessId
)

$ErrorActionPreference = 'Stop'
if ($PSCmdlet.ParameterSetName -eq 'Capture') {
    $game = (Get-Item -LiteralPath (Join-Path $InstallPath 'ShooterGame\Binaries\Win64\ArkAscendedServer.exe')).FullName
    $session = 'ASA-CF-' + [guid]::NewGuid().ToString('N')
    $TracePath = Join-Path ([IO.Path]::GetTempPath()) "$session.etl"
    $profile = (Join-Path $PSScriptRoot 'CurseForgeStartup.wprp') + '!AsaModNetwork'
    $gamePids = [Collections.Generic.HashSet[int]]::new()
    $wpr = Join-Path $env:SystemRoot 'System32\wpr.exe'
    & $wpr -start $profile -instancename $session
    if ($LASTEXITCODE -ne 0) { throw "无法启动 Windows 网络跟踪。请用管理员 PowerShell 运行，WPR 退出码 $LASTEXITCODE。" }
    try {
        Write-Host "跟踪已就绪。请在管理器启动此实例，最多等待 $Seconds 秒。"
        $timer = [Diagnostics.Stopwatch]::StartNew()
        do {
            $live = @(Get-Process -Name ArkAscendedServer -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $game })
            foreach ($process in $live) { [void]$gamePids.Add($process.Id) }
            if ($gamePids.Count -gt 0 -and $live.Count -eq 0) { break }
            Start-Sleep -Milliseconds 250
        } while ($timer.Elapsed.TotalSeconds -lt $Seconds)
    } finally {
        & $wpr -stop $TracePath -instancename $session
        if ($LASTEXITCODE -ne 0) {
            & $wpr -cancel -instancename $session
            throw '无法保存本次跟踪。'
        }
    }
    Write-Host "Windows 原始事件文件 $TracePath"
    if ($gamePids.Count -eq 0) { Write-Warning '采集期间未观察到所选安装目录的游戏进程。'; return }
    $GameProcessId = @($gamePids)
}

Write-Host "游戏进程 PID $($GameProcessId -join ', ')"
$endpoints = @{}
$records = foreach ($event in Get-WinEvent -Path $TracePath -Oldest) {
    if ($event.ProcessId -notin $GameProcessId) { continue }
    $values = @{}
    foreach ($field in ([xml]$event.ToXml()).Event.EventData.Data) {
        $values[$field.Name] = $field.InnerText
    }
    $peer = ''
    $raw = $null
    switch ($event.ProviderName) {
        'Microsoft-Windows-DNS-Client' {
            $type = switch ($values.QueryType) { 1 { 'A' } 28 { 'AAAA' } default { $values.QueryType } }
            $kind = "DNS $type"; $raw = $values.QueryStatus; $peer = $values.QueryName
        }
        'Microsoft-Windows-Winsock-AFD' {
            $socket = "$($event.ProcessId)/$($values.Endpoint)"
            if ($event.Id -in 4,5) {
                $endpoints[$socket] = "[$($values.Address)]:$($values.Port)"
                continue
            }
            $kind = 'Winsock NTSTATUS'
            $raw = if ($event.Id -ge 1000) { $values.Status } else { $values.Error }
            $peer = $endpoints[$socket]
        }
        'Microsoft-Windows-WinHttp' {
            $kind = 'WinHTTP'
            $raw = if ($event.Id -eq 1052) { $values.error } else { $values.Result }
            $peer = if ($event.Id -eq 1052) { $values.AddressName } else { $values.Api }
        }
        'Schannel' {
            $kind = 'TLS alert'; $raw = $values.AlertDesc; $peer = $values.TargetName
        }
        default { continue }
    }
    if (!$raw) { continue }
    $code = if ($raw -match '^0x') { [Convert]::ToUInt32($raw.Substring(2),16) } else { [uint32]$raw }
    if ($event.ProviderName -eq 'Microsoft-Windows-Winsock-AFD' -and $code -eq 259) { continue }
    if ($code -eq 0 -and $event.ProviderName -ne 'Microsoft-Windows-DNS-Client') { continue }
    [pscustomobject]@{
        Time = $event.TimeCreated.ToString('yyyy-MM-dd HH:mm:ss.fff')
        GamePID = $event.ProcessId
        Source = $kind
        EventID = $event.Id
        Code = $code
        Hex = '0x{0:X8}' -f $code
        PeerOrApi = $peer
    }
}
if ($records) {
    $records | Format-Table -AutoSize
    Write-Host '请按游戏报错时间、目标地址和 PID 核对。同一游戏进程也会连接 Steam、EOS 等服务。'
} else {
    Write-Host '本次跟踪未记录到所选游戏进程的 DNS 完成事件或非零连接错误码。请同时检查管理器的应用日志。'
}
