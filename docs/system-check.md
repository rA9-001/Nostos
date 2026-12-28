# The System check

Under **Home**, beside the overview.

Some things cost more frames than every tweak in the catalog put together, and no software can fix them:
a monitor left at 60 Hz, a single memory stick, memory running below the speed on its box, a graphics
card in the wrong slot. They are common because nothing in Windows ever mentions them.

The System check reads them from the machine and says, for each one, what it found, why it matters and
what to do.

**Reading changes nothing.** No setting is written and no privilege is needed. A finding whose fix is a
setting this program already has ("Game Mode is off") links to that row on the Tweaks page. Everything
else links to the Windows page where the switch is, or explains the BIOS setting or cable that is the fix.

## The health score

The welcome page starts with a score from 0 to 100 made of what the System check, Security and the
Watcher found. Each thing to fix takes 12 points off and each thing worth a look 4, but no page takes off
more than 45, and the Watcher, whose past problems cannot be undone, no more than 25. From 85 it is good,
from 60 fair, below that poor. The page lists the three things that would raise it most.

Not everything counts. Memory channels, the amount of memory, the card's slot, games on a hard disk, Game
Mode, background recording, GPU scheduling and the power plan are advice about speed and leave the score
alone. What two pages both report, such as a full drive, counts once.

## What it checks

Listed worst first: **Fix** (costing performance now, and fixable), **Consider** (a trade-off, or worth
a look), **Fine**, **Unknown** (could not be read on this machine, and the row says so).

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

**Memory speed.** The firmware's "speed" field usually reports what a module is running at, so on its own
it cannot tell a DDR4-3200 kit at 2933 from a DDR4-2933 kit. The rated speed is also read from the part
number, which for most kits spells it out (`F4-3600C16-8GVKC`, `CMK16GX4M2B3200C16`). A number there is
taken as a speed only when it is a common rated speed. When the rating cannot be read and the kit runs at
the standard speed for its type (DDR4 2666, DDR5 4800), the page suggests checking the box. If the profile
is already on, the processor or board may be the limit; the page cannot tell, and says so.

**Memory channels.** Counted from populated slots. Soldered LPDDR memory is wired across several channels
whatever the module count says, so it is never called single channel.

**Monitor on the processor's graphics.** Not judged on a machine with a battery: a laptop with two GPUs
drives its screen from the integrated one by design. Every NVIDIA adapter counts as a card; an AMD adapter
is integrated when it is named the way the Ryzen ones are ("AMD Radeon(TM) Graphics", "Radeon Vega 8
Graphics"); an Intel adapter is a card only when it is an Arc with a model number.

**Refresh rate.** Compared with the modes Windows itself offers at the current resolution, the same list
Settings shows. A rate the monitor is sold at but Windows does not offer usually means a cable or port that
cannot carry it. 59 and 60 Hz count as the same rate.

**Graphics card slot.** Only lanes are judged. A card drops to a lower PCI Express generation at idle to
save power, so "3.0 of 4.0" is reported but never called a fault.

**Free space.** Judged in gigabytes. "Keep 10% free" is advice from small drives; 9% of a 1 TB drive is
90 GB.

**Graphics driver.** Somebody may be on an older driver on purpose, so it is a suggestion, and only after a
year.

**GPU scheduling.** If it was never set, the row is Unknown and opens Windows' graphics settings.

## Drive and battery health

One row per drive, and one per battery on a laptop: what each says about itself.

**Drives.** An NVMe drive's health log (log 02h) and a SATA drive's SMART attributes, the same figures
CrystalDiskInfo shows. Windows lets any account ask for them, so there is no administrator prompt.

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

Otherwise it is healthy, and the row says how worn, how warm and how many hours it has run. A drive behind
a USB adapter or RAID controller usually answers neither query, and the row says so.

**Batteries.** The battery driver's own figures, the ones `powercfg /batteryreport` prints. What it holds now
against what it held new: 80% or more is fine, below 80% is worth considering, below half needs fixing. A
desktop has no row.

**Over time.** Each check, and the watcher every six hours, adds the day's reading of each drive and battery
to `health.json` beside the watcher's log (one reading a day, kept 400 days). Once there is a month of it, a
second row says which way each is going:

| Finding | Status |
|---|---|
| New unreadable sectors since the first reading | Fix |
| More sectors replaced with spares | Consider |
| Wear rising fast enough to reach the rated life within a year | Consider |
| Wear rate, and the years left at that rate | Fine |
| No measurable wear, or (a hard disk) no new damage | Fine |
| A battery losing 15 points a year or more | Consider |
| A battery losing fewer, or none | Fine |

Before the month is up there is no such row.

## Backup

Whether anything keeps a copy of Desktop, Documents and Pictures.

- **Fine:** OneDrive folder backup holds all three, File History is set up and ran within 14 days, or a backup
  program is installed (Macrium Reflect, Veeam, Acronis, Backblaze, Google Drive, Dropbox and others, by name;
  the row says that what they cover is theirs to know).
- **Consider:** OneDrive has only some of the three, or File History has not run for two weeks, usually because
  its drive is unplugged.
- **Fix:** nothing does.

The advice and the button point to **File History** to a drive of your own: local, no account, nothing in the
cloud. A cloud folder that already holds the files counts as a copy, but Nostos does not steer anyone towards one.

## What it does not check

- **Security, privacy and the network** have pages of their own: [security.md](security.md),
  [privacy.md](privacy.md), [network.md](network.md).
- **Resizable BAR.** There is no documented way to read whether it is on without the GPU vendor's own API or
  Direct3D 12.
- **Temperatures and throttling.** They need sensors read under load, which is what a monitoring tool is for.
- **Games outside Steam and Epic**, for the hard disk check. The storage view on the Apps page shows where the big
  folders are.

## How it reads the machine

No WMI. Everything is a documented Win32 call or registry value that needs no privilege:

- Memory modules: `GetSystemFirmwareTable('RSMB')`, parsed per the DMTF SMBIOS specification (DSP0134), type 17.
- Graphics adapters: the configuration manager (`CM_Get_DevNode_PropertyW`).
- SSD or hard disk: `IOCTL_STORAGE_QUERY_PROPERTY` with `StorageDeviceSeekPenaltyProperty`.

Each section is read on its own, and one that fails is reported as Unknown without taking the others with it. The
rules are in `crates/checks/src/system_check` and tested against machines that do not exist; the reading is in
`crates/machine/src/system_check`.
