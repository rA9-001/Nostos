<#
.SYNOPSIS
    Builds and runs what you just changed, without touching an installed copy.

.DESCRIPTION
    Runs the window from the build output in portable mode. That matters: an installed service
    answers with the tweaks it was built with, so a new window talking to it looks like a build
    that did not pick up your change. Portable mode ignores the service, and keeps the journal,
    presets and logs in a `data` folder beside the build output. Delete that folder to start
    clean.

    What this does not test is the service itself. For that see scripts\update-install.ps1.

.PARAMETER Elevated
    Start with administrator rights, so machine-wide tweaks can be applied. Costs one prompt
    per run. Without it they are reported as skipped.

.PARAMETER Release
    An optimised build: slower to make, and as fast as what people download.

.EXAMPLE
    .\scripts\dev.ps1 -Elevated
#>
# Everything unnamed is meant for the app.
[CmdletBinding(PositionalBinding = $false)]
param(
    [switch] $Elevated,
    [switch] $Release,
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]] $Arguments = @()
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    $build = @('build', '-p', 'nostos-app') + @(if ($Release) { '--release' })
    & cargo $build
    if ($LASTEXITCODE -ne 0) { throw 'the build failed' }

    $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $exe = Join-Path $target "$(if ($Release) { 'release' } else { 'debug' })\Nostos.exe"
    $start = @{ FilePath = $exe; ArgumentList = @('--portable') + $Arguments }
    if ($Elevated) { $start.Verb = 'RunAs' }
    Write-Host "$exe, data in $(Split-Path -Parent $exe)\data" -ForegroundColor DarkGray
    Start-Process @start
}
finally {
    Pop-Location
}
