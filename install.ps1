param(
    [string]$HandyDir = '',
    [switch]$NoLaunch
)

$ErrorActionPreference = 'Stop'

function Resolve-HandyDir([string]$ExplicitDir) {
    $candidates = @()
    if (-not [string]::IsNullOrWhiteSpace($ExplicitDir)) {
        $candidates += $ExplicitDir
    }
    if ($env:LOCALAPPDATA) { $candidates += (Join-Path $env:LOCALAPPDATA 'Handy') }
    if ($env:ProgramFiles) { $candidates += (Join-Path $env:ProgramFiles 'Handy') }
    if (${env:ProgramFiles(x86)}) { $candidates += (Join-Path ${env:ProgramFiles(x86)} 'Handy') }

    foreach ($dir in $candidates) {
        if ($dir -and (Test-Path (Join-Path $dir 'handy.exe'))) {
            return $dir
        }
    }
    throw 'Could not locate handy.exe. Pass -HandyDir "<path-to-Handy-folder>".'
}

$targetDir = Resolve-HandyDir $HandyDir
$dllTarget = Join-Path $targetDir 'wtsapi32.dll'

$prebuiltDll = Join-Path $PSScriptRoot 'wtsapi32.dll'
$builtDll    = Join-Path $PSScriptRoot 'target\release\wtsapi32.dll'

if (Test-Path $prebuiltDll) {
    $dllSource = $prebuiltDll
} else {
    Write-Host 'Building wtsapi32.dll from source (Release)...'
    Push-Location $PSScriptRoot
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed with exit code $LASTEXITCODE" }
    }
    finally {
        Pop-Location
    }
    $dllSource = $builtDll
}

if (-not (Test-Path $dllSource)) {
    throw "Plugin DLL not found at: $dllSource"
}

$running = Get-Process -Name 'handy' -ErrorAction SilentlyContinue
if ($running) {
    Write-Host 'Closing running Handy instance(s)...'
    $running | Stop-Process -Force
    Start-Sleep -Milliseconds 400
}

Copy-Item -Path $dllSource -Destination $dllTarget -Force
Write-Host "Installed Handy VRAM Guard to: $dllTarget"

if (-not $NoLaunch) {
    $exe = Join-Path $targetDir 'handy.exe'
    Start-Process -FilePath $exe
    Write-Host 'Launched Handy. Open Settings -> VRAM Guard.'
}
