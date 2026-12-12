<#
.SYNOPSIS
    Puts the code as it is now into the installed copy: the window and the background service.

.DESCRIPTION
    scripts\dev.ps1 runs a portable copy that ignores the installed service, which is right for
    most changes and wrong for anything the service does itself: a new IPC command, a change to
    drift reconciliation, an install that needs the service's privilege. Those reach the machine
    only when the service is the new build too.

    This publishes into a staging folder first, and only when that succeeded stops the service,
    copies the new build over the folder it runs from (dist\ unless the service is registered
    somewhere else), and starts it again. A build that fails leaves the installed copy exactly as
    it was.

    Stopping and starting the service needs administrator rights. Run it once with -Register and
    accept the prompt: that creates a scheduled task, "Nostos dev update", allowed to run this
    script elevated. From then on a plain run starts that task and asks nothing. Without the
    task, every run asks for administrator rights instead.

    The task runs this file from this repository as you, with your administrator rights, so
    anybody able to edit this file could have it run elevated. On a machine where only you edit
    the repository that is the same trust a UAC prompt you always click through gives; on a
    shared machine, use -Unregister and accept the prompt each time.

    The output is also written to artifacts\update-install.log, because an elevated run happens
    in a window, or a task, of its own and takes what it printed with it.

.PARAMETER Output
    Where to install. Defaults to the folder the installed service runs from, or dist\.

.PARAMETER Register
    Create the scheduled task, so later runs need no prompt. Asks for administrator rights once.

.PARAMETER Unregister
    Remove the scheduled task. Later runs ask for administrator rights each time again.

.EXAMPLE
    .\scripts\update-install.ps1 -Register     # once
    .\scripts\update-install.ps1               # every time after, no prompt
#>
[CmdletBinding()]
param(
    [string] $Output,
    [switch] $Register,
    [switch] $Unregister,

    # Set by the scheduled task, so a run it starts does the work instead of starting the task.
    [switch] $FromTask
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$staging = Join-Path $root 'artifacts\install-staging'
$log = Join-Path $root 'artifacts\update-install.log'

$service = Get-CimInstance Win32_Service -Filter "Name='Nostos'" -ErrorAction SilentlyContinue
if (-not $Output) {
    $registered = if ($service -and $service.PathName -match '^"([^"]+)"') { $Matches[1] }
                  elseif ($service) { ($service.PathName -split ' ')[0] }
    $Output = if ($registered) { Split-Path -Parent $registered } else { Join-Path $root 'dist' }
}

$taskName = 'Nostos dev update'
$elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()
            ).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)

function Invoke-Elevated([string[]] $extra) {
    $arguments = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$PSCommandPath`"") + $extra
    $process = Start-Process powershell.exe -Verb RunAs -ArgumentList $arguments -Wait -PassThru
    return $process.ExitCode
}

# ---------------------------------------------------------------- the scheduled task

if ($Register -or $Unregister) {
    if (-not $elevated) {
        $code = Invoke-Elevated @(if ($Register) { '-Register' } else { '-Unregister' })
        if ($code -ne 0) { throw "could not change the scheduled task (exit $code)" }
    }
    elseif ($Unregister) {
        Unregister-ScheduledTask -TaskName $taskName -Confirm:$false -ErrorAction SilentlyContinue
    }
    else {
        $user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
        $action = New-ScheduledTaskAction -Execute 'powershell.exe' -WorkingDirectory $root `
            -Argument "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$PSCommandPath`" -FromTask"
        # Interactive: runs only while you are signed in, as you, so the build sees your SDK,
        # your NuGet cache and your PATH. Highest: with your administrator token, no prompt.
        $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
        $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries `
            -ExecutionTimeLimit (New-TimeSpan -Minutes 30) -MultipleInstances IgnoreNew
        Register-ScheduledTask -TaskName $taskName -Action $action -Principal $principal -Settings $settings `
            -Description 'Publishes the Nostos repository over the installed copy and restarts its service. Started on demand by scripts\update-install.ps1; never on a schedule.' `
            -Force | Out-Null
    }

    $present = [bool](Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue)
    Write-Host $(if ($present) { "registered: '$taskName'. Updates no longer ask for administrator rights." }
                 else { "not registered. Updates ask for administrator rights each time." }) -ForegroundColor Green
    return
}

if (-not $elevated) {
    $task = Get-ScheduledTask -TaskName $taskName -ErrorAction SilentlyContinue
    if ($task) {
        # No prompt: the task already has the rights. Wait for it, then show what it printed.
        $started = Get-Date
        Start-ScheduledTask -TaskName $taskName
        Write-Host 'updating the installed copy (this takes a few minutes)...' -ForegroundColor Cyan
        do {
            Start-Sleep -Seconds 2
            $state = (Get-ScheduledTask -TaskName $taskName).State
        } while ($state -eq 'Running' -or ((Get-Date) - $started).TotalSeconds -lt 4)

        if (Test-Path $log) { Get-Content $log | Where-Object { $_ -notmatch '^\*{5,}|^(Windows PowerShell transcript|Start time|End time|Username|RunAs User|Configuration Name|Machine|Host Application|Process ID|PSVersion|PSEdition|PSCompatibleVersions|BuildVersion|CLRVersion|WSManStackVersion|PSRemotingProtocolVersion|SerializationVersion|Transcript started)' } }
        $result = (Get-ScheduledTaskInfo -TaskName $taskName).LastTaskResult
        if ($result -ne 0) { throw "update failed (exit $result); see $log" }
        return
    }

    # No task: one prompt for the whole run, rather than one for the stop and another for the start.
    Write-Host "Tip: '.\scripts\update-install.ps1 -Register' once, and later updates will not ask." -ForegroundColor DarkGray
    $code = Invoke-Elevated @('-Output', "`"$Output`"")
    if (Test-Path $log) { Get-Content $log }
    if ($code -ne 0) { throw "update failed (exit $code); see $log" }
    return
}

New-Item -ItemType Directory -Force (Split-Path -Parent $log) | Out-Null
Start-Transcript -Path $log -Force | Out-Null
try {
    # The window is compiled ahead of time, and the AOT compiler finds the MSVC linker through
    # vswhere, which lives under a path with parentheses in it.
    $installer = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer'
    if (Test-Path (Join-Path $installer 'vswhere.exe')) { $env:PATH = "$installer;$env:PATH" }

    # The SDK on this machine flags its own ahead-of-time compiler package (NU1903), and warnings
    # are errors here, so every local publish fails on something no code change can fix. MSBuild
    # reads environment variables as properties, so this turns the audit off for this run only,
    # without touching publish.ps1 or the project files. Releases are built by CI, which is
    # unaffected.
    $env:NuGetAudit = 'false'

    # Built first, beside the install rather than over it, while the old copy keeps running.
    & (Join-Path $PSScriptRoot 'publish.ps1') -Output $staging

    # A window started from the folder holds its files open just as the service does.
    $outputFull = [System.IO.Path]::GetFullPath($Output)
    Get-Process Nostos, nos -ErrorAction SilentlyContinue |
        Where-Object { $_.Path -and $_.Path.StartsWith($outputFull, [StringComparison]::OrdinalIgnoreCase) } |
        ForEach-Object { Write-Host "closing $($_.Name) ($($_.Id))"; Stop-Process -Id $_.Id -Force }

    if ($service -and (Get-Service -Name 'Nostos').Status -ne 'Stopped') {
        Write-Host 'stopping the service' -ForegroundColor Cyan
        Stop-Service -Name 'Nostos' -Force
        (Get-Service -Name 'Nostos').WaitForStatus('Stopped', [TimeSpan]::FromSeconds(30))
    }

    # Mirror, so a file the new build no longer has does not linger beside it. Robocopy's exit
    # codes below 8 are all kinds of success.
    Write-Host "copying into $Output" -ForegroundColor Cyan
    robocopy $staging $Output /MIR /NFL /NDL /NJH /NJS /NP /R:3 /W:1 | Out-Null
    if ($LASTEXITCODE -ge 8) { throw "copying into $Output failed (robocopy $LASTEXITCODE)" }

    if ($service) {
        Write-Host 'starting the service' -ForegroundColor Cyan
        Start-Service -Name 'Nostos'
        (Get-Service -Name 'Nostos').WaitForStatus('Running', [TimeSpan]::FromSeconds(30))
    }

    $version = (Get-Item (Join-Path $Output 'Nostos.Service.exe')).VersionInfo.ProductVersion
    Write-Host "installed copy updated: $Output ($version)" -ForegroundColor Green
}
catch {
    Write-Host "FAILED: $_" -ForegroundColor Red
    if ($service -and (Get-Service -Name 'Nostos').Status -ne 'Running') {
        # Never leave the machine without its service because a build broke.
        try { Start-Service -Name 'Nostos' } catch { Write-Host "the service could not be restarted: $_" -ForegroundColor Red }
    }
    Stop-Transcript | Out-Null
    exit 1
}
Stop-Transcript | Out-Null
