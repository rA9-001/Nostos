<#
.SYNOPSIS
    Builds Nostos.exe the way a release does: one file that carries the service and the watcher.

.PARAMETER Output
    The folder to put it in. Defaults to dist.

.PARAMETER Portable
    Write a portable.txt beside it, so the app keeps its data beside itself and never installs
    the service.

.PARAMETER Version
    Stamp this version into the programs. The release workflow passes the git tag. Without it
    they are 0.0.0, which every release is newer than.

.EXAMPLE
    .\scripts\publish.ps1 -Portable -Output dev
#>
[CmdletBinding()]
param(
    [string] $Output = 'dist',
    [switch] $Portable,
    [string] $Version
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
# The build of the window needs whole paths.
$built = Join-Path $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($target) 'release'
$before = $env:NOSTOS_VERSION, $env:NOSTOS_SERVICE_EXE, $env:NOSTOS_WATCH_EXE

function Invoke-Build([string[]] $packages) {
    $arguments = @('build', '--release', '--locked') + ($packages | ForEach-Object { '-p', $_ })
    & cargo $arguments
    if ($LASTEXITCODE -ne 0) { throw "building $packages failed" }
}

Push-Location $root
try {
    $env:NOSTOS_VERSION = $Version

    # First the two background programs, which the build of the window then takes in.
    Invoke-Build 'nostos-service', 'nostos-watch'
    $env:NOSTOS_SERVICE_EXE = Join-Path $built 'nostos-service.exe'
    $env:NOSTOS_WATCH_EXE = Join-Path $built 'nostos-watch.exe'
    Invoke-Build 'nostos-app'

    New-Item -ItemType Directory -Force $Output | Out-Null
    Copy-Item (Join-Path $built 'Nostos.exe') $Output -Force
    if ($Portable) { New-Item -ItemType File -Force (Join-Path $Output 'portable.txt') | Out-Null }

    $exe = Get-Item (Join-Path $Output 'Nostos.exe')
    Write-Host ('{0}  ({1:N1} MB)' -f $exe.FullName, ($exe.Length / 1MB)) -ForegroundColor Green
}
finally {
    $env:NOSTOS_VERSION, $env:NOSTOS_SERVICE_EXE, $env:NOSTOS_WATCH_EXE = $before
    Pop-Location
}
