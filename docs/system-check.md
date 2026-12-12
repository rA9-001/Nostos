# The System check tab

Some things cost more frames than every tweak in the catalog put together, and none of them can
be fixed in software: a monitor left at 60 Hz, a single memory stick, memory running below the
speed on its box, a graphics card in the wrong slot. They are common because nothing in Windows
ever mentions them.

The System check reads them from the machine and says, for each one, what it found, why it
matters and what to do. It is the first tab, because it is where somebody new should start.

**Reading changes nothing.** No setting is written and no privilege is needed. A finding whose
fix is a setting this program already has ("Game Mode is off") links to that row on the Tweaks
tab, where the change is journalled and can be undone like any other. Everything else links to
the Windows page where the switch is, or explains the BIOS setting or cable that is the fix.

The same check runs in a terminal:

```
nos check              # every check, with what to do for anything not fine
nos check --details    # and why each one matters
```

## What it checks

Listed worst first: **Fix** (costing performance now, and fixable), **Consider** (a trade-off,
or worth a look), **Fine**, **Unknown** (could not be read on this machine, which is said in so
many words rather than passed).

| Check | Read from | Fix | Consider |
| --- | --- | --- | --- |
| Monitor plugged into the graphics card | Display devices (`EnumDisplayDevices`), Device Manager | A desktop's main display on the processor's graphics while a graphics card is present; no graphics driver installed | |
| Refresh rate | Display modes (`EnumDisplaySettings`) | Running below the fastest rate Windows offers at that resolution | |
| Memory channels | Firmware SMBIOS table, type 17 | One module (on a desktop) | |
| Memory speed | SMBIOS, plus the module's part number | Running below its rated speed | At the standard speed with no rating to compare against |
| Memory installed | SMBIOS, `GlobalMemoryStatusEx` | Under 8 GB | Under 16 GB |
| Graphics card slot | Device Manager PCI Express properties | Fewer lanes than the card has | |
| Graphics driver | Device Manager driver date | | More than a year old |
| Power plan | Active power scheme, battery state | Power saver | On battery |
| Paging file | `PagingFiles` in Memory Management | None configured | |
| Space on the Windows drive | The drive | Under 20 GB free | Under 50 GB, or under 5% |
| Games on an SSD | Steam's `libraryfolders.vdf`, Epic's manifests, the drive's seek penalty | | A library with games on a hard disk |
| Game Mode | `HKCU\Software\Microsoft\GameBar` | | Off |
| Background recording | Game DVR policy and per-user settings | | On |
| Hardware-accelerated GPU scheduling | `HwSchMode` | | Off |
| Memory Integrity | The kernel's code integrity flags | | On |

### The judgement calls, and why

**Memory speed.** The firmware's "speed" field usually reports what a module is running at, not
what it was sold as, so on its own it cannot tell a DDR4-3200 kit at 2933 from a DDR4-2933 kit.
The rated speed is also read from the part number, which for most kits spells it out
(`TEAMGROUP-UD4-3200`, `F4-3600C16-8GVKC`, `CMK16GX4M2B3200C16`). A number in a part number is
only taken as a speed when it is a common rated speed, so a capacity or batch code is never
mistaken for one. When the kit's rating cannot be read and it is running at the standard speed
for its type (DDR4 2666, DDR5 4800), the page suggests checking the box rather than claiming a
fault. The fix text says that the processor or board may be the limit if the profile is already
on: the page cannot tell that from a profile that is off.

**Memory channels.** Counted from populated slots. Soldered LPDDR memory is wired across several
channels whatever the module count says, so a laptop reporting one LPDDR5 "module" is never
called single channel.

**Monitor on the processor's graphics.** Not judged on a machine with a battery: a laptop with
two GPUs drives its screen from the integrated one by design. A graphics card is told from
integrated graphics by PCI vendor and name: every NVIDIA adapter is a card; an AMD adapter is
integrated when it is named the way the Ryzen ones are ("AMD Radeon(TM) Graphics", "Radeon Vega
8 Graphics"); an Intel adapter is a card only when it is an Arc with a model number, since the
Core Ultra processors' own graphics are also called Arc.

**Refresh rate.** Compared with the modes Windows itself offers at the current resolution, the
same list Settings shows. A rate the monitor is sold at but Windows does not offer usually means
a cable or port that cannot carry it; the page says so in words rather than inventing a number
it cannot read. 59 and 60 Hz count as the same rate.

**Graphics card slot.** Only lanes are judged. A card drops to a lower PCI Express generation at
idle to save power, and the reading is taken at idle, so "3.0 of 4.0" is reported but never
called a fault. Lanes are not dropped at idle the same way.

**Free space.** In gigabytes, not as a percentage: "keep 10% free" is advice from small drives,
and 9% of a 1 TB drive is 90 GB.

**Memory Integrity.** A real security feature with a real cost in some games. It is never called
a problem, never switched by this program, and not offered as a tweak. The page says what it
costs and where the switch is, and notes that some anti-cheat systems require it on.

**Graphics driver.** A working older driver is not a fault; somebody may be on one on purpose.
So an old driver is a suggestion, and only after a year.

## What it does not check

- **Resizable BAR.** There is no documented way to read whether it is on without the GPU vendor's
  own API or Direct3D 12, and a guess would be worse than nothing.
- **Temperatures and throttling.** They need sensors read under load, which is a monitoring tool,
  not a check.
- **Games not installed through Steam or Epic.** Other launchers have no library list this can
  read. The Apps tab, sorted largest first, shows where the big installs are.

## How it reads the machine

No WMI. Everything is a documented Win32 call or registry value, read in about a tenth of a
second, safe on any thread, and visible to ahead-of-time compilation:

- Memory modules: `GetSystemFirmwareTable('RSMB')`, parsed per the DMTF SMBIOS specification
  (DSP0134), type 17. Structures shorter than the current specification are read without the
  fields they lack, and a table cut short is read as far as it goes.
- Graphics adapters: the configuration manager (`CM_Get_DevNode_PropertyW`), with the PCI Express
  link keys from `pciprop.h` and the driver keys from `devpkey.h`.
- SSD or hard disk: `IOCTL_STORAGE_QUERY_PROPERTY` with `StorageDeviceSeekPenaltyProperty`, asked
  of the volume with no access rights, which needs no privilege.
- Memory Integrity: `NtQuerySystemInformation(SystemCodeIntegrityInformation)`, which says what
  is running rather than what was asked for at the last boot.

Each section is read on its own, and a section that fails is reported as Unknown without taking
the others with it. The rules themselves are plain arithmetic over what was read
(`Nostos.Core/SystemCheck`), tested against machines that do not exist: one memory stick, a
60 Hz monitor, a card in an x4 slot, a laptop, a pagefile turned off.
