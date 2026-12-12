# NOVA HUB — verificación del arranque de NOVA Agent en Windows.
# Compila nova-agent y nova-devbridge, los arranca y prueba: proceso independiente, named pipe,
# puerto 5174, /rpc y /events. Deja el informe en scripts\verify-agent.log.
#
# Uso (desde la carpeta nova-hub):
#   powershell -ExecutionPolicy Bypass -File scripts\verify-agent.ps1

$ErrorActionPreference = 'Continue'
Add-Type -AssemblyName System.Net.Http   # Windows PowerShell 5.1 no lo carga por defecto
$root = Split-Path -Parent $PSScriptRoot
$log = Join-Path $PSScriptRoot 'verify-agent.log'
$bridgeErr = Join-Path $PSScriptRoot 'devbridge.stderr.log'
$base = 'http://127.0.0.1:5174'
$results = New-Object System.Collections.ArrayList
Remove-Item $log, $bridgeErr -ErrorAction SilentlyContinue

function Log([string]$s) { Write-Host $s; Add-Content -Path $log -Value $s -Encoding UTF8 }
function Result([string]$name, [bool]$ok, [string]$detail) {
    [void]$results.Add([pscustomobject]@{ Prueba = $name; OK = $ok; Detalle = $detail })
    $mark = if ($ok) { '[OK]   ' } else { '[FALLO]' }
    Log ("{0} {1} — {2}" -f $mark, $name, $detail)
}
function Rpc($method, $params) {
    $body = if ($null -ne $params) { @{ method = $method; params = $params } } else { @{ method = $method } }
    Invoke-RestMethod -Method Post -Uri "$base/rpc" -ContentType 'application/json' -Body ($body | ConvertTo-Json -Depth 6 -Compress) -TimeoutSec 20
}

Set-Location $root
Log "NOVA — verificación de NOVA Agent · $(Get-Date -Format s)"
Log "Carpeta: $root"
Log "rustc: $(rustc --version 2>&1) · node: $(node --version 2>&1)"
Log ''

# 0. Estado previo
$prev = Get-Process nova-agent, nova-devbridge -ErrorAction SilentlyContinue
if ($prev) { Log "Procesos previos: $(($prev | ForEach-Object { "$($_.ProcessName)#$($_.Id)" }) -join ', ')" }
Get-Process nova-devbridge -ErrorAction SilentlyContinue | Stop-Process -Force
$sd = node "$PSScriptRoot\shutdown-agent.mjs" 2>&1
Log "Cierre ordenado de un agente previo: $sd"
Start-Sleep -Milliseconds 800

# 1. Compilación
Log ''
Log '== cargo build -p nova-agent -p nova-devbridge =='
cargo build -p nova-agent -p nova-devbridge 2>&1 | ForEach-Object { Log "$_" }
Result 'Compilación' ($LASTEXITCODE -eq 0) "cargo terminó con código $LASTEXITCODE"
if ($LASTEXITCODE -ne 0) { Log 'Se detiene: la compilación falló.'; exit 1 }

$targetDir = (cargo metadata --format-version 1 --no-deps | ConvertFrom-Json).target_directory
$agentExe = Join-Path $targetDir 'debug\nova-agent.exe'
$bridgeExe = Join-Path $targetDir 'debug\nova-devbridge.exe'
Result 'nova-agent.exe existe' (Test-Path $agentExe) $agentExe
Result 'nova-devbridge.exe existe' (Test-Path $bridgeExe) $bridgeExe

# 2. Arranque del puente (que inicia el agente como proceso independiente)
$bridge = Start-Process -FilePath $bridgeExe -WorkingDirectory $root -PassThru -WindowStyle Hidden -RedirectStandardError $bridgeErr
$health = $null
for ($i = 0; $i -lt 60 -and -not $health; $i++) {
    Start-Sleep -Milliseconds 250
    try { $health = Invoke-RestMethod -Uri "$base/health" -TimeoutSec 15 } catch { }
}
Result 'Puente responde /health' ($null -ne $health) "PID puente $($bridge.Id)"
if ($health -and -not $health.agent) { Log "Error del agente según el puente: $($health.error)" }

# 3. Puerto 5174 y su dueño
$listen = Get-NetTCPConnection -LocalPort 5174 -State Listen -ErrorAction SilentlyContinue
$owner = if ($listen) { (Get-Process -Id $listen[0].OwningProcess).ProcessName } else { 'nadie' }
Result 'Puerto 5174 en escucha' ([bool]$listen) "dueño: $owner (127.0.0.1, solo desarrollo)"

# 4. Proceso del agente, padre y named pipe
$agentProc = Get-Process nova-agent -ErrorAction SilentlyContinue | Select-Object -First 1
if ($agentProc) {
    $cim = Get-CimInstance Win32_Process -Filter "ProcessId = $($agentProc.Id)"
    Result 'nova-agent en ejecución' $true "PID $($agentProc.Id), iniciado por PID $($cim.ParentProcessId)"
} else {
    Result 'nova-agent en ejecución' $false 'no hay proceso nova-agent'
}
$pipe = [System.IO.Directory]::GetFiles('\\.\pipe\') | Where-Object { $_ -like '*nova-agent-v1*' }
Result 'Named pipe \\.\pipe\nova-agent-v1' ([bool]$pipe) ($(if ($pipe) { $pipe } else { 'no existe' }))

# 5. /rpc
try {
    $info = (Rpc 'agent_info').ok
    Result '/rpc agent_info' ($null -ne $info) "versión $($info.version), protocolo $($info.protocol), datos $($info.data_dir)"
} catch { Result '/rpc agent_info' $false $_.Exception.Message }

try {
    $prov = (Rpc 'providers_status').ok
    foreach ($p in $prov) {
        $where = if ($p.presence.state -eq 'DETECTED') { $p.presence.location } else { 'no detectado' }
        Log ("   Proveedor {0}: {1} · {2} juegos · error: {3}" -f $p.label, $where, $p.games_found, $p.error)
        foreach ($w in $p.warnings) { Log "     aviso: $w" }
    }
    Result '/rpc providers_status' $true "$(@($prov).Count) proveedor(es)"
} catch { Result '/rpc providers_status' $false $_.Exception.Message }

try {
    $games = @((Rpc 'library_list' @{ include_hidden = $true }).ok)
    Result '/rpc library_list' $true "$($games.Count) juegos en la biblioteca"
    $games | Select-Object -First 25 | ForEach-Object {
        $ac = if ($_.compat -and $_.compat.level -eq 'BLOCKED') { ' · QR bloqueado: ' + ($_.compat.reasons -join ',') } else { '' }
        $art = @($_.artwork | ForEach-Object { $_.kind }) -join '/'
        Log ("   - {0} [{1}] {2} · arte: {3}{4}" -f $_.name, $_.display_source_label, $_.install_state, $(if ($art) { $art } else { 'ninguno' }), $ac)
    }
} catch { Result '/rpc library_list' $false $_.Exception.Message }

# 6. /events (SSE) mientras se lanza un escaneo
try {
    $client = New-Object System.Net.Http.HttpClient
    $client.Timeout = [TimeSpan]::FromSeconds(60)
    $req = New-Object System.Net.Http.HttpRequestMessage 'GET', "$base/events"
    $resp = $client.SendAsync($req, [System.Net.Http.HttpCompletionOption]::ResponseHeadersRead).Result
    $reader = New-Object System.IO.StreamReader($resp.Content.ReadAsStreamAsync().Result)
    [void](Rpc 'library_scan')
    $events = @()
    $deadline = (Get-Date).AddSeconds(30)
    while ((Get-Date) -lt $deadline -and -not ($events -match 'scan_finished')) {
        $t = $reader.ReadLineAsync()
        if ($t.Wait(2000) -and $t.Result) { if ($t.Result.StartsWith('data:')) { $events += $t.Result.Substring(5).Trim() } }
    }
    $kinds = ($events | ForEach-Object { ($_ | ConvertFrom-Json).kind }) -join ', '
    $gotFinished = @($events -match 'scan_finished').Count -gt 0
    Result '/events recibe eventos' $gotFinished "eventos: $kinds"
    $reader.Dispose(); $client.Dispose()
} catch { Result '/events recibe eventos' $false $_.Exception.Message }

# 7. Independencia: el agente sobrevive al cierre del puente
Stop-Process -Id $bridge.Id -Force
Start-Sleep -Seconds 1
$alive = if ($agentProc) { Get-Process -Id $agentProc.Id -ErrorAction SilentlyContinue } else { $null }
Result 'Agente sigue vivo sin el puente' ([bool]$alive) 'proceso independiente del cliente que lo inició'

# 8. Cierre ordenado
$sd = node "$PSScriptRoot\shutdown-agent.mjs" 2>&1
Start-Sleep -Seconds 1
$gone = -not (Get-Process nova-agent -ErrorAction SilentlyContinue)
Result 'Cierre ordenado del agente' ($gone -and "$sd" -eq 'closed') "respuesta: $sd"

Log ''
if (Test-Path $bridgeErr) { Log '== salida del puente =='; Get-Content $bridgeErr -Encoding UTF8 | ForEach-Object { Log "   $_" } }
$failed = @($results | Where-Object { -not $_.OK }).Count
Log ''
Log $(if ($failed -eq 0) { "RESULTADO: todo correcto ($($results.Count) pruebas)." } else { "RESULTADO: $failed de $($results.Count) pruebas fallaron." })
Log "Informe: $log"
