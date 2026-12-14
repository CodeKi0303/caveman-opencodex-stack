# Read-only Windows check for the local Caveman bridge. Run as the desktop user.
# Does not send requests, start or stop programs, edit settings or read credentials.
$ErrorActionPreference = 'Stop'
function Read-CavemanListenerReport {
    $homeDir = $env:CAVEMAN_CLIENT_HOME
    if (!$homeDir) { $homeDir = Join-Path $env:LOCALAPPDATA 'Caveman\v2' }
    if (![IO.Path]::IsPathRooted($homeDir)) { 'PROFILE=INVALID_PATH'; return }
    $active = Join-Path $homeDir 'active'
    if (!(Test-Path -LiteralPath $active -PathType Leaf)) { 'PROFILE=NOT_SELECTED'; return }
    $meta = Get-Item -Force -LiteralPath $active
    if ($meta.Length -gt 260 -or $meta.Attributes -band [IO.FileAttributes]::ReparsePoint) { 'PROFILE=INVALID_SELECTION'; return }
    $label = [IO.File]::ReadAllText($active)
    if ($label -cnotmatch '^[a-zA-Z0-9_-]{1,52}\z') { 'PROFILE=INVALID_SELECTION'; return }
    $location = Join-Path $homeDir ("profiles\" + $label + '.json')
    $item = Get-Item -LiteralPath $location -Force
    if ($item.Length -gt 4194304 -or $item.Attributes -band [IO.FileAttributes]::ReparsePoint) { 'PROFILE=INVALID_METADATA'; return }
    $profile = [IO.File]::ReadAllText($location) | ConvertFrom-Json -ErrorAction Stop
    $port = [int]$profile.port
    if ($profile.name -cne $label -or $port -lt 1024 -or $port -gt 65535) { 'PROFILE=INVALID_METADATA'; return }
    'PROFILE=OK'
    "PORT=$port"
    $used = Test-Path -LiteralPath (Join-Path $homeDir 'managed.json')
    "MANAGED_SETTINGS=$used"
    $connections = @(Get-NetTCPConnection -State Listen -LocalPort $port -ErrorAction SilentlyContinue |
        Where-Object {$_.LocalAddress -in @('127.0.0.1','0.0.0.0','::')})
    $bridge = @(Get-Process -Name Bridge -ErrorAction SilentlyContinue)
    "BRIDGE_PROCESSES=$($bridge.Count)"
    $bridgeOwns = $false
    if ($connections.Count -gt 0) {
        foreach ($c in $connections) {
            $belongs = $c.OwningProcess -in $bridge.Id
            if ($belongs -and $c.LocalAddress -eq "127.0.0.1") { $bridgeOwns = $true }
            "PORT_PID=$($c.OwningProcess) BRIDGE_PROCESS=$belongs"
        }
    } else {
        'PORT_PID=NONE'
    }
    $sock = [Net.Sockets.Socket]::new([Net.Sockets.AddressFamily]::InterNetwork,
        [Net.Sockets.SocketType]::Stream,[Net.Sockets.ProtocolType]::Tcp)
    try {
        $sock.ExclusiveAddressUse = $true
        $sock.Bind([Net.IPEndPoint]::new([Net.IPAddress]::Loopback,$port))
        'BIND=AVAILABLE'
    } catch {
        if ($bridgeOwns) { 'BIND=BRIDGE_LISTENING' }
        else { switch ($_.Exception.GetBaseException().NativeErrorCode) {
            10048 { 'BIND=OCCUPIED' }
            10013 { 'BIND=DENIED_OR_EXCLUSIVE' }
            default { 'BIND=OTHER_ERROR' }
        } }
    } finally { $sock.Dispose() }
    $codexDir = $env:CODEX_HOME
    if (!$codexDir) { $codexDir = Join-Path $env:USERPROFILE '.codex' }
    $cfg = Join-Path $codexDir 'config.toml'
    if (Test-Path -LiteralPath $cfg -PathType Leaf) {
        $file = Get-Item -LiteralPath $cfg -Force
        "CODEX_CONFIG=PRESENT LINK=$([bool]($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) READONLY=$($file.IsReadOnly)"
    } else { 'CODEX_CONFIG=ABSENT' }
}
try { Read-CavemanListenerReport } catch { 'CHECK=UNAVAILABLE' }
