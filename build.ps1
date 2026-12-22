# LL Controller and LL Receiver, made by JadaDev (JADOVEX).
# Builds everything into two folders next to this file:
#   JadaDev LL Controller\LL_Controller.exe   for your own computer
#   JadaDev LL Receiver\LL_RDP.exe            for Windows servers
#   JadaDev LL Receiver\LL_RDP_linux          for Linux servers (x86-64, any distribution)
#
# Needs Rust with the Visual Studio C++ tools, Node.js, and once:
#   rustup target add x86_64-unknown-linux-musl
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

function Invoke-Step($name, [scriptblock]$run) {
    Write-Host "== $name" -ForegroundColor Cyan
    & $run
    if ($LASTEXITCODE -ne 0) { throw "$name failed" }
}

Invoke-Step 'Windows receiver' { cargo build --release -p lifeline-agent }
Invoke-Step 'Linux receiver' { cargo build --release -p lifeline-agent --target x86_64-unknown-linux-musl --target-dir target/linux }
Push-Location app
try {
    if (-not (Test-Path node_modules)) { Invoke-Step 'Interface packages' { npm.cmd ci --no-fund --no-audit } }
    Invoke-Step 'Controller' { npx.cmd tauri build --no-bundle }
} finally { Pop-Location }

$controller = 'JadaDev LL Controller'
$receiver = 'JadaDev LL Receiver'
New-Item -ItemType Directory -Force $controller, $receiver | Out-Null
Copy-Item app/src-tauri/target/release/LL_Controller.exe "$controller/LL_Controller.exe"
Copy-Item target/release/LL_RDP.exe "$receiver/LL_RDP.exe"
Copy-Item target/linux/x86_64-unknown-linux-musl/release/LL_RDP "$receiver/LL_RDP_linux"
Get-ChildItem $controller, $receiver | Select-Object Name, @{ n = 'MB'; e = { [math]::Round($_.Length / 1MB, 1) } }
