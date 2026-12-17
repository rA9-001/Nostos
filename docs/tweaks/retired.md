# Retired tweaks

Entries taken out of the catalog. Nostos no longer offers them, never puts them in a preset, and
never re-applies them when Windows changes them back. Their definitions stay in the catalog files
so that a PC that applied one can still undo it to exactly what was there before: the Tweaks page
shows a card listing any that are still applied, with one button to undo them all.

The list is `CatalogFactory.RetiredIds`. A retired id must keep its definition; a test fails if
one is deleted.

| Tweak | Why it went |
| --- | --- |
| `update.pin-windows-version` | Goes stale: a pinned version stops getting security updates once it is out of service. *Wait a year before the big Windows upgrade* does the same job without that. |
