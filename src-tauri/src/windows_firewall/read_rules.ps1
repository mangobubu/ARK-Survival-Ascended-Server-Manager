$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)

$names = @{}
foreach ($name in (ConvertFrom-Json -InputObject $env:ASA_FIREWALL_RULE_NAMES)) {
    $names[$name] = $name
}
$policy = New-Object -ComObject HNetCfg.FwPolicy2
$existing = @(foreach ($rule in $policy.Rules) {
    if (!$names.ContainsKey($rule.Name)) { continue }

    $protocol = switch ($rule.Protocol) {
        6 { 'TCP' }
        17 { 'UDP' }
        default { 'Other' }
    }
    [pscustomobject]@{
        name = $names[$rule.Name]
        protocol = $protocol
        local_ports = if ($protocol -in 'TCP', 'UDP') { [string]$rule.LocalPorts } else { '' }
        inbound = $rule.Direction -eq 1
        allow = $rule.Action -eq 1
        enabled = $rule.Enabled
        profiles = $rule.Profiles
    }
})
ConvertTo-Json -InputObject $existing -Compress
