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

$running = Get-Process -Name 'handy' -ErrorAction SilentlyContinue
if ($running) {
    Write-Host 'Closing running Handy instance(s)...'
    $running | Stop-Process -Force
    Start-Sleep -Milliseconds 400
}

if (Test-Path $dllTarget) {
    Remove-Item -Path $dllTarget -Force
    Write-Host "Removed Handy VRAM Guard from: $dllTarget"
} else {
    Write-Host "Plugin was not installed at: $dllTarget"
}

if (-not $NoLaunch) {
    $exe = Join-Path $targetDir 'handy.exe'
    Start-Process -FilePath $exe
    Write-Host 'Relaunched Handy without plugin.'
}
