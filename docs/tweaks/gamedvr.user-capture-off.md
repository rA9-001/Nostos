# gamedvr.user-capture-off

**Group:** Performance & Gaming · **Improves:** Performance · **Risk:** Safe · **Evidence:** Measured · **Scope:** User · **Reboot:** no

> Gives the program in front of you, games above all, the CPU and GPU time Windows was spending on background work. Expect fewer dips on a busy or modest PC, not more FPS on a fast one.

## What it changes

`HKCU\System\GameConfigStore`
`GameDVR_Enabled` (REG_DWORD) → `0`

## Note on scope

This is a per-user key. When the optimizer service applies it, it must impersonate the signed-in
user first — a service running as `LocalSystem` writing to `HKCU` writes to `SYSTEM`'s own hive,
which achieves nothing.

See [architecture.md](../architecture.md#user-scoped-tweaks) for how the service handles this.

## Revert

Click **Revert** on its row in the app, or undo it from the History tab.
