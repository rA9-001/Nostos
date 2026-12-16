# The Security page

Two things, kept apart: a **check** that reads how well this PC is protected, and a **category of
tweaks** on the Tweaks page that closes things most people never use.

**Nostos never turns a protection off.** Tools of this kind often disable Defender, SmartScreen,
account control or processor mitigations to gain a few frames. None of that is in the catalog,
and a test in CI fails if a tweak touches those settings.

The check runs in a terminal too: `nos security`, or `nos security --details`.

## What it checks

Reading changes nothing and needs no administrator rights. Something that could not be read is
reported as unknown, never as fine.

| Check | Read from | When it is not fine |
| --- | --- | --- |
| Antivirus | Windows Security Center | **Fix** |
| Firewall | Windows Security Center | **Fix** |
| User Account Control | `EnableLUA`, `ConsentPromptBehaviorAdmin` | **Fix**, also when set to never ask |
| Drive encryption | The shell property behind Explorer's padlock | Never flagged: it says whether the drive is encrypted, and that it is optional |
| Secure Boot | `SecureBoot\State` | Consider |
| TPM | `Tbsi_GetDeviceInfo` | Consider when missing or 1.2 |
| Memory Integrity | The kernel's code integrity flags | Consider |
| Sign-in secrets (LSA protection) | `Lsa\RunAsPPL` | Consider; links to the tweak |
| Password at sign-in | `Winlogon\AutoAdminLogon` | Consider |
| Remote Desktop | `fDenyTSConnections`, policy first | Consider when on; links to the tweak |

Security Center's verdict is used for the antivirus and firewall, so a third-party product counts.
When its service is not running it always answers "poor", as Microsoft documents, so that answer
is treated as unknown rather than as an accusation.

**Memory Integrity** can cost a few percent in some games. It is listed here, as the protection it
is, and no longer on the System check as something to reconsider. Nostos switches it neither way.

## The tweaks

Every one is journalled and undoable like any other, and has a page under
[tweaks/](tweaks/) saying what it changes and what it costs. Their registry values are the ones
Windows' own policy definitions name, except where the page says otherwise.

| Tweak | In the Security profile |
| --- | --- |
| [Keep SmartScreen on](tweaks/security.smartscreen-on.md) | yes |
| [Block potentially unwanted programs](tweaks/security.pua-protection.md) | yes |
| [Stop USB sticks starting programs](tweaks/security.autorun-off.md) | yes |
| [Turn off LLMNR](tweaks/security.llmnr-off.md) | yes |
| [Show file extensions](tweaks/security.file-extensions-shown.md) | yes |
| [Turn off Remote Assistance](tweaks/security.remote-assistance-off.md) | yes |
| [Turn off Remote Desktop](tweaks/security.remote-desktop-off.md) | no: it could lock you out of a PC you reach that way |
| [Protect sign-in secrets](tweaks/security.lsa-protection.md) | no: it needs a restart and can stop old sign-in add-ons |

## What it does not do

It is not an antivirus and does not scan for malware. It does not judge whether your passwords
are good, whether your programs are up to date, or whether your router is safe.
