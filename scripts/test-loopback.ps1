# Decode actual host packets in memory; no desktop screenshots or videos are saved.
param([string]$HostExe = "$PSScriptRoot\..\target\release\hybrid-host.exe")
$ErrorActionPreference = 'Stop'
$ffmpeg = if ($env:HYBRID_FFMPEG) { $env:HYBRID_FFMPEG } else { (Get-Command ffmpeg -CommandType Application).Source }
$socket = [Net.Sockets.UdpClient]::new([Net.IPEndPoint]::new([Net.IPAddress]::Loopback, 0))
$port = $socket.Client.LocalEndPoint.Port
$socket.Dispose()
$progress = [IO.Path]::GetTempFileName()
$receiver = $sender = $null
try {
    $receiver = Start-Process $ffmpeg -PassThru -NoNewWindow -RedirectStandardOutput $progress -ArgumentList @(
        '-nostdin', '-hide_banner', '-loglevel', 'error', '-progress', 'pipe:1', '-f', 'mpegts',
        '-i', "udp://127.0.0.1:${port}?localaddr=127.0.0.1", '-frames:v', '30', '-f', 'null', '-')
    $sender = Start-Process $HostExe -PassThru -NoNewWindow -ArgumentList @('stream', '--port', $port, '--seconds', '5')
    # Retain native handles before exit (Windows PowerShell otherwise loses ExitCode).
    $null = $receiver.Handle
    $null = $sender.Handle
    if (!$receiver.WaitForExit(22000) -or $receiver.ExitCode -ne 0 -or !(Select-String -Quiet -Path $progress -Pattern '^frame=30$')) {
        throw "Loopback receiver failed: exit=$($receiver.ExitCode), progress=$(Get-Content -Raw $progress)"
    }
    if (!$sender.WaitForExit(12000) -or $sender.ExitCode -ne 0) { throw 'Bounded host stream failed to exit cleanly.' }
    'PASS: decoded 30 live desktop frames from the loopback H.264 stream.'
} finally {
    if ($null -ne $receiver -and !$receiver.HasExited) { $receiver.Kill(); $receiver.WaitForExit() }
    if ($null -ne $sender -and !$sender.HasExited) { taskkill /PID $sender.Id /T /F | Out-Null }
    Remove-Item -LiteralPath $progress
}
