# NOVA HUB — verificación del entorno de desarrollo (solo lectura: no instala nada).
# Uso:  powershell -ExecutionPolicy Bypass -File scripts\check-env.ps1

$ok = $true
function Check($name, $scriptBlock, $hint) {
    try {
        $v = & $scriptBlock 2>$null
        if ($LASTEXITCODE -ne 0 -or -not $v) { throw "no encontrado" }
        Write-Host ("[OK]    {0,-22} {1}" -f $name, ($v | Select-Object -First 1))
    } catch {
        Write-Host ("[FALTA] {0,-22} {1}" -f $name, $hint) -ForegroundColor Yellow
        $script:ok = $false
    }
}

Check "Rust (rustc)"  { rustc --version }  "winget install --id Rustlang.Rustup -e  (y reinicia la terminal)"
Check "Cargo"         { cargo --version }  "Se instala con rustup"
Check "Toolchain MSVC" { $t = rustup show active-toolchain; if ($t -match "msvc") { $t } } "rustup default stable-msvc"
Check "Node.js"       { node --version }   "winget install --id OpenJS.NodeJS.LTS -e"
Check "npm"           { npm --version }    "Se instala con Node.js"

# MSVC Build Tools (C++): vswhere viene con el instalador de Visual Studio.
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$msvc = $null
if (Test-Path $vswhere) {
    $msvc = & $vswhere -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath -latest
}
if ($msvc) { Write-Host ("[OK]    {0,-22} {1}" -f "MSVC Build Tools", $msvc) }
else {
    Write-Host ("[FALTA] {0,-22} {1}" -f "MSVC Build Tools", "Instala 'Build Tools for Visual Studio' con 'Desarrollo para el escritorio con C++'") -ForegroundColor Yellow
    $ok = $false
}

# WebView2 (Evergreen): clave de registro del runtime.
$wv = $null
foreach ($k in @(
    "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}",
    "HKCU:\Software\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}")) {
    if (Test-Path $k) { $wv = (Get-ItemProperty $k).pv; break }
}
if ($wv) { Write-Host ("[OK]    {0,-22} {1}" -f "WebView2", $wv) }
else { Write-Host ("[FALTA] {0,-22} {1}" -f "WebView2", "https://developer.microsoft.com/microsoft-edge/webview2/") -ForegroundColor Yellow; $ok = $false }

if ($ok) { Write-Host "`nTodo listo para compilar NOVA HUB." -ForegroundColor Green }
else { Write-Host "`nInstala lo que falta y vuelve a ejecutar este script." -ForegroundColor Yellow; exit 1 }
