#Requires -Version 5.1
[CmdletBinding()]
param(
    [ValidateRange(1, 2147483647)] [int]$ManagerProcessId,
    [ValidateRange(1, 604800)] [int]$DurationSeconds = 28800,
    [ValidateRange(1, 3600)] [int]$IntervalSeconds = 60,
    [string]$OutputPath = (Join-Path ([IO.Path]::GetTempPath()) ("asa-memory-{0:yyyyMMdd-HHmmss}.csv" -f (Get-Date)))
)

$ErrorActionPreference = 'Stop'
if ($ManagerProcessId) {
    $manager = Get-Process -Id $ManagerProcessId
} else {
    $managers = @(Get-Process -Name 'asa-server-manager' -ErrorAction SilentlyContinue)
    if ($managers.Count -ne 1) { throw '请先启动管理器。存在多个进程时请用 -ManagerProcessId 指定目标。' }
    $manager = $managers[0]
}
if (Test-Path -LiteralPath $OutputPath) { throw "输出文件已存在，拒绝覆盖 $OutputPath" }
$started = $manager.StartTime
$intervalMs = [long]$IntervalSeconds * 1000
$durationMs = [long]$DurationSeconds * 1000
$watch = [Diagnostics.Stopwatch]::StartNew()
$first = $true
$csvOptions = @{ LiteralPath = $OutputPath; Encoding = 'UTF8' }
if ($PSVersionTable.PSVersion.Major -lt 6) { $csvOptions.NoTypeInformation = $true }
Write-Host "仅采样 PID $($manager.Id) 和其 WebView2 子进程，输出到 $OutputPath"
do {
    $current = Get-Process -Id $manager.Id -ErrorAction SilentlyContinue
    if (!$current -or $current.StartTime -ne $started) { break }
    $children = @(Get-CimInstance -Query "SELECT ProcessId, ParentProcessId, CreationDate FROM Win32_Process WHERE Name='msedgewebview2.exe'")
    # 限定父子关系和创建时间，不计入游戏、SteamCMD 或独立 RCON 采集进程。
    $parents = @{ ([int]$manager.Id) = $started }
    do {
        $prior = $parents.Count
        foreach ($child in $children) {
            $parent = [int]$child.ParentProcessId
            if ($parents.ContainsKey($parent) -and $child.CreationDate -ge $parents[$parent]) {
                $parents[[int]$child.ProcessId] = $child.CreationDate
            }
        }
    } while ($parents.Count -gt $prior)

    $privateBytes = 0L
    $workingBytes = 0L
    $handles = 0
    $views = 0
    foreach ($id in $parents.Keys) {
        if ($id -eq $manager.Id) { continue }
        $view = Get-Process -Id $id -ErrorAction SilentlyContinue
        if (!$view -or $view.ProcessName -ne 'msedgewebview2' -or $view.HasExited) { continue }
        $privateBytes += $view.PrivateMemorySize64
        $workingBytes += $view.WorkingSet64
        $handles += $view.HandleCount
        $views++
    }
    if ($current.HasExited) { break }
    $row = [PSCustomObject]@{
        Time = (Get-Date).ToString('o')
        ManagerPid = $current.Id
        ManagerPrivateMiB = [math]::Round($current.PrivateMemorySize64 / 1MB, 2)
        ManagerWorkingMiB = [math]::Round($current.WorkingSet64 / 1MB, 2)
        ManagerHandles = $current.HandleCount
        WebViewProcesses = $views
        WebViewPrivateMiB = [math]::Round($privateBytes / 1MB, 2)
        WebViewWorkingMiB = [math]::Round($workingBytes / 1MB, 2)
        WebViewHandles = $handles
    }
    if ($first) {
        $row | Export-Csv @csvOptions -NoClobber
        $first = $false
    } else {
        $row | Export-Csv @csvOptions -Append
    }
    # 按启动时刻对齐采样，查询耗时超过间隔时跳过错过的采样点。
    # 全程使用毫秒，避免 PowerShell 5.1 将不足半秒的等待四舍五入为 0。
    $elapsedMs = $watch.ElapsedMilliseconds
    $nextMs = $elapsedMs - ($elapsedMs % $intervalMs) + $intervalMs
    $waitMs = [math]::Min($nextMs, $durationMs) - $elapsedMs
    if ($waitMs -le 0) { break }
    Start-Sleep -Milliseconds $waitMs
} while ($watch.ElapsedMilliseconds -lt $durationMs)
Write-Host "采样结束，已用时 $([int]$watch.Elapsed.TotalSeconds) 秒。"
