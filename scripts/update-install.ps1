<#
.SYNOPSIS
    Builds the code as it is now and puts its background service over the installed one.

.DESCRIPTION
    For changes to what the service does: scripts\dev.ps1 never uses it. The build comes first,
    so one that fails leaves the installed copy as it was. Replacing the service asks for
    administrator rights once. Afterwards start dist\Nostos.exe, the window that belongs to it.
#>
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
& (Join-Path $PSScriptRoot 'publish.ps1') -Output (Join-Path $root 'dist')

# The account that may talk to the service: yours, not that of whoever confirms the prompt.
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$exe = Join-Path $root 'dist\Nostos.exe'
$setup = Start-Process $exe -ArgumentList '--setup-service', $sid -Verb RunAs -Wait -PassThru
if ($setup.ExitCode -ne 0) { throw "the service could not be replaced (exit $($setup.ExitCode))" }

$installed = Get-Item (Join-Path $env:ProgramFiles 'Nostos\Nostos.Service.exe')
Write-Host "installed: $($installed.FullName) ($($installed.VersionInfo.ProductVersion))" -ForegroundColor Green
