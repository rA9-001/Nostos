# security.file-extensions-shown

**Group:** Security · **Improves:** Security · **Risk:** Safe · **Evidence:** Plausible · **Scope:** User · **Reboot:** no

> Closes a way into this PC that most people never use, or turns on a protection Windows has and leaves off. Costs no speed and gains none.

## What it changes

- `HKCU\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\Advanced`
  `HideFileExt` (REG_DWORD) -> `0`

## Why

Windows hides the ending of known file types, so "invoice.pdf.exe" is shown as "invoice.pdf". Showing it makes the oldest trick in the book visible.

## Mechanism

The same switch as Explorer > View > Show > File name extensions, for the signed-in user.

## How much this is worth, honestly

`Plausible`: the mechanism is documented by Microsoft, and what it prevents cannot be measured on
one PC. It makes one kind of attack harder. It does not replace updates, an antivirus or care
about what you run, and it changes nothing about speed.

## Trade-off

Renaming a file now includes its ending; Explorer warns before it is changed. Open Explorer
windows show it after a refresh.

## Revert

Reverting it (the **Revert** button on its row in the app, or the History tab) puts back what was there before, including "not set".
