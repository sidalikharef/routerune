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
  Write-Host 'Waiting for the official service to finish startup'
  try {
    (Get-Service -Name $svc).WaitForStatus('Running',[TimeSpan]::FromSeconds(60))
  }
  catch {
    & sc.exe queryex $svc
    throw
  }
  Write-Host 'Official service running; stopping for the RouteRune start test'
  & sc.exe stop $svc
  if ($LASTEXITCODE -ne 0) { & sc.exe queryex $svc; throw 'Fixture service stop request failed' }
  try {
    (Get-Service -Name $svc).WaitForStatus('Stopped',[TimeSpan]::FromSeconds(60))
  }
  catch {
    & sc.exe queryex $svc
    throw
  }
  Write-Host 'Dedicated service is stopped'
}
function New-FixtureKeyPair($name) {
  # Use OpenSSL's X25519 key generation in the disposable runner, avoiding
  # Windows wg.exe's stdin transport entirely. Verify DER type and exact lengths.
  $openssl = 'C:\Program Files\Git\usr\bin\openssl.exe'
  if (-not (Test-Path -LiteralPath $openssl)) {
    $openssl = (Get-Command openssl.exe -ErrorAction Stop).Source
  }
  $privatePath = Join-Path $root "$name-private.der"
  $publicPath = Join-Path $root "$name-public.der"
  try {
    & $openssl genpkey -algorithm X25519 -outform DER -out $privatePath
    if ($LASTEXITCODE -ne 0) { throw 'OpenSSL X25519 generation failed' }
    & $openssl pkey -inform DER -in $privatePath -pubout -outform DER -out $publicPath
    if ($LASTEXITCODE -ne 0) { throw 'OpenSSL X25519 public key extraction failed' }
    $priv = [IO.File]::ReadAllBytes($privatePath)
    $pub = [IO.File]::ReadAllBytes($publicPath)
    if ($priv.Length -ne 48 -or $pub.Length -ne 44) { throw 'Unexpected X25519 DER lengths' }
    $privPrefix = [BitConverter]::ToString([byte[]]($priv[0..15])).Replace('-','')
    $pubPrefix = [BitConverter]::ToString([byte[]]($pub[0..11])).Replace('-','')
    if ($privPrefix -ne '302E020100300506032B656E04220420' -or $pubPrefix -ne '302A300506032B656E032100') { throw 'Unexpected X25519 DER headers' }
    return [pscustomobject]@{
      Private = [Convert]::ToBase64String([byte[]]($priv[16..47]))
      Public = [Convert]::ToBase64String([byte[]]($pub[12..43]))
    }
  }
  finally {
    Remove-Item -LiteralPath $privatePath,$publicPath -Force -ErrorAction SilentlyContinue
  }
}

try {
  Write-Host 'Generating ephemeral fixture keys'
  $ka=New-FixtureKeyPair 'a'; $kb=New-FixtureKeyPair 'b'
  $a=$ka.Private; $b=$kb.Private; $ap=$ka.Public; $bp=$kb.Public
  $ka=$null;$kb=$null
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
    $service = Get-Service -Name $svc -ErrorAction SilentlyContinue
    if ($service) {
      if ($service.Status -eq 'StartPending') {
        $service.WaitForStatus('Running',[TimeSpan]::FromSeconds(30))
        $service.Refresh()
      }
      if ($service.Status -eq 'Running') {
        & sc.exe stop $svc
        if ($LASTEXITCODE -ne 0) { throw "Fixture cleanup stop failed for $svc" }
      }
      $service.WaitForStatus('Stopped',[TimeSpan]::FromSeconds(30))
      $service.Dispose()
      Invoke-WireGuardService '/uninstalltunnelservice' $name
      for ($attempt=0; $attempt -lt 20; $attempt++) {
        $remaining=Get-Service -Name $svc -ErrorAction SilentlyContinue
        if (-not $remaining) { break }
        $remaining.Dispose()
        Start-Sleep -Milliseconds 500
      }
      if (Get-Service -Name $svc -ErrorAction SilentlyContinue) { throw "Fixture cleanup did not remove $svc" }
      Write-Host "Removed test service $svc"
    }
  }
  Remove-Item -LiteralPath $root -Recurse -Force
  if (Test-Path -LiteralPath $root) { throw 'Fixture folder cleanup failed' }
  Write-Host 'Verified both test services and ephemeral config directory removed'
}
# The Rust test above explicitly checks its own exit status, and cleanup above
# throws unless service and directory removal were verified. Reset the stale
# native exit code only after successful test AND cleanup.
exit 0
