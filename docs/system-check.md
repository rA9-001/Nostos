# The System check

Under **Home**, beside the overview.

Some things cost more frames than every tweak in the catalog put together, and none of them can
be fixed in software: a monitor left at 60 Hz, a single memory stick, memory running below the
speed on its box, a graphics card in the wrong slot. They are common because nothing in Windows
ever mentions them.

The System check reads them from the machine and says, for each one, what it found, why it
matters and what to do. The welcome page, which the app opens on, starts with a health score from
0 to 100: what the System check, Security and the Watcher found, each thing to fix taking 12
points off and each thing worth a look 4, no page taking off more than 45 (the Watcher, whose
past problems cannot be undone, no more than 25). It lists the three things that would raise it
most, each opening its page. Below that, it shows the outcome next to
security, free space and startup apps, and leads here.

**Reading changes nothing.** No setting is written and no privilege is needed. A finding whose
fix is a setting this program already has ("Game Mode is off") links to that row on the Tweaks
tab, where the change is journalled and can be undone like any other. Everything else links to
the Windows page where the switch is, or explains the BIOS setting or cable that is the fix.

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

**Graphics driver.** A working older driver is not a fault; somebody may be on one on purpose.
So an old driver is a suggestion, and only after a year.

## Drive and battery health

One row per drive, and one per battery on a laptop: what each says about itself.

**Drives.** An NVMe drive's SMART / Health Information log page (NVMe log 02h), and a SATA
drive's SMART attribute table, both asked of the drive with no access rights requested — which
Windows allows any account, so no administrator prompt. The same figures CrystalDiskInfo shows:

| Finding | From | Status |
|---|---|---|
| The drive says it is failing | SATA SMART predict-failure, or any NVMe critical-warning bit | Fix |
| Sectors it could not read | SATA attributes 197 (pending) and 198 (uncorrectable) | Fix |
| Spare blocks below its maker's threshold | NVMe available spare against its threshold | Fix |
| Past its rated life | NVMe "percentage used" or an SSD's life attribute (231, 233, 177, 169, 202) at 100% | Fix |
| Most of its rated life used | the same at 80% or more | Consider |
| Damaged sectors replaced with spares | SATA attribute 5 | Consider |
| Data integrity errors | NVMe media errors | Consider |
| Running hot | 70 °C for an SSD, 55 °C for a hard disk | Consider |

Otherwise it is healthy, and the row says how worn, how warm and how many hours it has run. A
drive behind a USB adapter or RAID controller usually answers neither query, and says so.

**Batteries.** The battery driver's own figures, asked through SetupAPI and
`IOCTL_BATTERY_QUERY_INFORMATION` — the same numbers `powercfg /batteryreport` prints, without
the administrator rights that command wants. What it holds now against what it held new: 80% or
more is fine, below 80% is worth considering, below half needs fixing. A desktop has no row.

**Over time.** Each check, and the watcher every six hours, adds the day's reading of each drive
and battery to `health.json` beside the watcher's log (one reading a day, kept a little over a
year). Once there is a month of it, a second row says which way each is going:

| Finding | Status |
|---|---|
| New unreadable sectors since the first reading | Fix |
| More sectors replaced with spares | Consider |
| Wear rising fast enough to reach the rated life within a year | Consider |
| Wear rate, and the years left at that rate | Fine |
| No measurable wear, or (a hard disk) no new damage | Fine |
| A battery losing 15 points a year or more | Consider |
| A battery losing fewer, or none | Fine |

Before the month is up, and while nothing changes, there is no row: it appears when the trend
has something to say.

## Backup

Whether anything keeps a copy of Desktop, Documents and Pictures (`backup.files`): fine when
OneDrive folder backup holds all three (their shell folder paths are inside an OneDrive account's
folder), when File History is set up and its catalogue changed within 14 days, or when a backup
program is installed (Macrium Reflect, Veeam, Acronis, Backblaze, Google Drive, Dropbox and
others, by name: what they cover is theirs to know, and the row says so). Worth considering when
OneDrive has only some of the three, or File History has not run for two weeks (usually its drive
is unplugged). Needs fixing when nothing does.

The advice and the button point to **File History** to a drive of the user's own: local, no
account, nothing in the cloud. A cloud folder that already holds the files counts as a copy, but
Nostos does not steer anyone towards one.

## What it does not check

- **Security.** That has a page of its own: see [security.md](security.md).
- **Privacy.** Also its own page: see [privacy.md](privacy.md).
- **Network.** Its own page too, since it measures rather than reads: see [network.md](network.md).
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

Each section is read on its own, and a section that fails is reported as Unknown without taking
the others with it. The rules themselves are plain arithmetic over what was read
(`Nostos.Core/SystemCheck`), tested against machines that do not exist: one memory stick, a
60 Hz monitor, a card in an x4 slot, a laptop, a pagefile turned off.
