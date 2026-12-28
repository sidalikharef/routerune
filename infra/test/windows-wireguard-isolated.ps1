# Run ONLY on a disposable GitHub-hosted Windows runner. Test keys are throwaway;
# allowed routes are exact RFC1918 host IPs, endpoints loopback, no public tunnel.
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:ROUTERUNE_WINDOWS_ISOLATED_TEST -ne '1') { throw 'Disposable CI only' }
$root = 'C:\ProgramData\RouteRune\WireGuard'
if (Test-Path -LiteralPath $root) { throw 'Test folder already exists' }
$exe = 'C:\Program Files\WireGuard\wireguard.exe'
$wg = 'C:\Program Files\WireGuard\wg.exe'
if (-not (Test-Path -LiteralPath $exe) -or -not (Test-Path -LiteralPath $wg)) { throw 'Official WireGuard missing' }
New-Item -ItemType Directory -Path $root | Out-Null
& icacls.exe $root /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Test folder ACL failed' }
function Invoke-WireGuardService($operation, $argument, $allowFailure = $false) {
  $p = Start-Process -FilePath $exe -ArgumentList @($operation,$argument) -PassThru
  if (-not $p.WaitForExit(30000)) {
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
    if (-not $allowFailure) { throw "Official WireGuard $operation timed out" }
    return
  }
  if ($p.ExitCode -ne 0 -and -not $allowFailure) { throw "Official WireGuard $operation failed with $($p.ExitCode)" }
}
function Prepare-Profile($name, $private, $peer, $address, $peerAddress, $port, $peerPort) {
  Write-Host "Preparing isolated profile $name"
  $path = Join-Path $root "$name.conf"
  @"
[Interface]
PrivateKey = $private
Address = $address/32
ListenPort = $port
[Peer]
PublicKey = $peer
AllowedIPs = $peerAddress/32
Endpoint = 127.0.0.1:$peerPort
PersistentKeepalive = 1
"@ | Set-Content -LiteralPath $path -Encoding ascii
  Write-Host 'Installing dedicated service'
  Invoke-WireGuardService '/installtunnelservice' $path
  Write-Host 'Service install command exited'
  $svc='WireGuardTunnel$'+$name
  Write-Host 'Setting manual startup'
  & sc.exe config $svc start= demand
  if($LASTEXITCODE -ne 0) { throw 'Manual startup configuration failed' }
  & sc.exe stop $svc | Out-Null
  (Get-Service -Name $svc).WaitForStatus('Stopped',[TimeSpan]::FromSeconds(30))
  Write-Host 'Dedicated service is stopped'
}
function Get-WgPublicKey($key) {
  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $wg
  $psi.Arguments = 'pubkey'
  $psi.UseShellExecute = $false
  $psi.RedirectStandardInput = $true
  $psi.RedirectStandardOutput = $true
  $psi.CreateNoWindow = $true
  $p = [System.Diagnostics.Process]::Start($psi)
  # Supply the exact 44 ASCII bytes and EOF; no console encoding, BOM or newline conversion.
  if ($key -notmatch "^[A-Za-z0-9+/]{43}=$") { throw "Invalid synthetic private-key length or format" }
  $bytes = [System.Text.Encoding]::ASCII.GetBytes($key)
  $p.StandardInput.BaseStream.Write($bytes, 0, $bytes.Length)
  $p.StandardInput.BaseStream.Flush()
  $p.StandardInput.BaseStream.Close()
  $value = $p.StandardOutput.ReadToEnd().Trim()
  if (-not $p.WaitForExit(5000) -or $p.ExitCode -ne 0) { throw 'Fixture public-key derivation failed' }
  return $value
}
try {
  Write-Host 'Generating ephemeral fixture keys'
  $a=(& $wg genkey).Trim(); $b=(& $wg genkey).Trim()
  $ap=Get-WgPublicKey $a; $bp=Get-WgPublicKey $b
  if ($a.Length -ne 44 -or $b.Length -ne 44 -or $ap.Length -ne 44 -or $bp.Length -ne 44) { throw 'Fixture key generation failed' }
  Prepare-Profile 'rr-win-ci' $a $bp '10.251.253.1' '10.251.253.2' '51875' '51876'
  Prepare-Profile 'rr-win-peer' $b $ap '10.251.253.2' '10.251.253.1' '51876' '51875'
  $a=$null;$b=$null
  if (-not $env:ROUTERUNE_WINDOWS_TEST_BINARY -or -not (Test-Path -LiteralPath $env:ROUTERUNE_WINDOWS_TEST_BINARY -PathType Leaf)) { throw 'Acceptance binary missing' }
  $runner = Get-Item -LiteralPath $env:ROUTERUNE_WINDOWS_TEST_BINARY
  Write-Host 'Running actual Windows lifecycle and handshake acceptance'
  & $runner.FullName --ignored --nocapture
  if ($LASTEXITCODE -ne 0) { throw 'Windows tunnel acceptance failed' }
}
finally {
  foreach ($name in @('rr-win-ci','rr-win-peer')) {
    $svc = 'WireGuardTunnel$' + $name
    if (Get-Service -Name $svc -ErrorAction SilentlyContinue) {
      & sc.exe stop $svc 2>$null | Out-Null
      Invoke-WireGuardService '/uninstalltunnelservice' $name $true
    }
  }
  Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
