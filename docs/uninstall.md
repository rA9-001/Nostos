# Removing Nostos

Open **Settings** (the gear in the top right) and use **Remove Nostos from this PC**. When it
finishes, deleting the file it names, normally just `Nostos.exe`, is all that is left to do.

## What it does, in order

1. **Puts your settings back.** Every applied tweak is reverted with the value that was captured
   before the change, the same way **Revert everything** does it.
2. **Stops the background watcher** (`nostos-watch.exe`) and takes its "Nostos Watch" entry out of
   this account's startup programs.
3. **Puts programs you set to start later back** into the normal startup list. The scheduled tasks
   that started them are deleted.
4. **Stops and deletes the background service**, behind one administrator prompt, and only if the
   service is installed. Its folder, `C:\Program Files\Nostos`, goes a moment after it stops.
5. **Deletes `%ProgramData%\Nostos`**: the journal, the logs, the presets and the settings.
6. **Deletes `%LocalAppData%\Nostos`**: the watcher, its log, and the health history.

Then it names what is left for you to delete and offers to close itself. If something could not be
removed, most often a file held open by another program, it names the exact path.

Reverting comes first because it needs both the service, which writes the machine-wide values, and
the journal, which holds the original ones. That is also why unticking **Undo the changes Nostos
made** is a real decision: the changes stay, and the only record of them is deleted. The page says
so before the second click.

Programs you uninstalled, updates you installed and files you cleaned up stay as they are.

## The administrator prompt

It appears only when the service is installed, or when files the service wrote cannot be deleted
without it. If you decline it, removal stops and says so. By then the tweaks have already been
undone.

The elevated half is `Nostos.Service.exe remove`. It takes no arguments on purpose: an elevated
process that deletes whatever folder an unelevated caller names would delete anything for anybody.

## What it deliberately leaves

**System Restore points.** Nostos asks Windows for one before risky changes. They protect
everything else on the PC as well, and Windows removes them on its own schedule.

## A portable copy

It keeps its journal, presets and logs in a `data` folder beside itself and has no service. The
tweaks it applied are on the machine like any others, so remove it the same way and then delete
`Nostos.exe` and `data`.

## Doing it by hand

If the window will not start, put the settings back first if you can: start `Nostos.exe` as
administrator (right-click, **Run as administrator**; in safe mode if need be) and use **Revert
everything** on the History page. Nothing else undoes the tweaks. Failing that, copy
`%ProgramData%\Nostos\journal.jsonl` somewhere: it records every prior value, and the next step
deletes it.

Then, from an elevated PowerShell:

```powershell
Stop-Process -Name nostos-watch -ErrorAction SilentlyContinue
Remove-ItemProperty HKCU:\Software\Microsoft\Windows\CurrentVersion\Run -Name 'Nostos Watch' -ErrorAction SilentlyContinue
& "$env:ProgramFiles\Nostos\Nostos.Service.exe" remove
Remove-Item -Recurse -Force $env:LocalAppData\Nostos -ErrorAction SilentlyContinue
```

`remove` deletes the service, `%ProgramData%\Nostos` and `C:\Program Files\Nostos`. If that program is
gone too:

```powershell
sc.exe stop Nostos
sc.exe delete Nostos
Remove-Item -Recurse -Force $env:ProgramData\Nostos
```

Programs set to start later are tasks in the Task Scheduler folder `Nostos\Start later`: delete them
there and switch the programs on again in Task Manager. Then delete `Nostos.exe`.
