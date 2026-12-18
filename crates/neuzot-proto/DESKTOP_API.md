# Desktop state

The existing Store exposes three read-only topics. Applications send actions to
the component that owns the value. A subscriber renders observations and never
sends an action, persists settings or shows an OSD in response to a frame.

| Rust type | Value and scope | Change path |
| --- | --- | --- |
| `Appearance` | Effective light/dark and sRGB accent, per user | Drawer saves the existing preferences. Store resolves saved and automatic settings. |
| `Workspace` | Active workspace, layout, windows and focus, per compositor connection | Use the existing compositor controls. The compositor publishes a complete view on a change. |
| `Devices` | Audio outputs and inputs with gain, mute and default flags, plus backlight percentage | Existing shortcut and Control Center workers change hardware once, query its result and provide feedback. Store observes the device state. |

## Client

Use `neuzot_shell_common::desktop`. In a Tokio context, a single read is
`desktop::query::<desktop::Devices>().await?`. For a live view, subscribe
directly. This is the Drawer callback in `apps/neuzot-drawer/src/main.rs`.

```rust
let _devices = desktop::subscribe(move |value| {
    desktop_tx.send(app::AppCommand::Devices(value)).is_ok()
});
```

The message type selects the topic. Keep the handle for the lifetime of the
view. The callback runs on the shared I/O worker. Queue work on the UI loop
and return false if the receiver is gone. Dropping the handle stops the task.
A workspace subscriber must already be connected to the corresponding
Wayland display in the same process.

## Ordering and lifetime

On the session bus, `org.neuzot.Store` at `/org/neuzot/Store` accepts
`SubscribeDesktop(s topic, ah sources) → h`. The returned Unix stream carries
newline-terminated JSON `Snapshot<T>` values up to 4 MiB per frame. The first
value is the initial query. The receiver is registered before this value is
sampled. A change during transmission makes the next read ready.

Each frame contains the full current value. Slow readers can skip intermediate
values. Duplicates and older revisions on the same socket are ignored. A gap
needs no extra query. EOF, a truncated or invalid frame, or a connection failure
leads to a fresh subscription with a fresh revision cursor. The client bounds
initial synchronization at five seconds and backs off from 100 ms to three
seconds. No action is queued for reconnect.

- `appearance` and `devices` take no source descriptors. Only subscribers keep
  observation active. On resuming from idle the first query waits for a fresh
  sample. Store checks theme input metadata every 500 ms and resolves it again
  at least every 60 seconds while subscribed. Palette changes can advance the
  revision even when light mode and accent stay the same. This lets the drawer
  refresh local background and text colors without watching CSS or probing
  the system color scheme. File metadata stays inside the Store.
  Device probing runs every two
  seconds or on `RefreshDesktopDevices()`, a coalesced hint with no command.
  Unknown gain or brightness uses `None`. A measured zero is `Some(0)`.
- `workspace` takes exactly one connected compositor stream. The client requests
  `watch-desktop <WAYLAND_DISPLAY>` on its existing compositor IPC endpoint.
  The compositor checks the display name and matches kernel credentials to a
  live Wayland client. Each Store subscription has a private source and output.
  Lock, loss of the Wayland client or closure of either endpoint ends delivery.
  No window list is broadcast on D-Bus or stored in the database.

During Store loss the UI can keep its last confirmed value. Direct compositor
commands, hardware actions and Wayland clipboard transfers remain independent.
An already subscribed control panel catches up when the Store returns.
See [the isolated Lab](../../LAB.md) for the `desktop-state` scenario.
