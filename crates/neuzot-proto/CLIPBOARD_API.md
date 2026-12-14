# Neuzot Clipboard D-Bus contract

This contract is platform-neutral at the application boundary. One per-user
clipboard service owns the current selection and history. Each active desktop
session registers an adapter that imports that session's native clipboard and
publishes service changes back to its compositor. Payloads are opaque bytes
identified by MIME type, so text, images, and other formats use the same API.

## Bus object

- Bus name: `org.neuzot.Clipboard`
- Object path: `/org/neuzot/Clipboard`
- Interface: `org.neuzot.Clipboard`

Shared Rust metadata types and these constants live in `neuzot-proto`.

## Methods

| Method | D-Bus input | D-Bus output | Semantics |
| --- | --- | --- | --- |
| `GetCurrent` | — | `(t, a(st))` | Return revision and current MIME/size pairs. |
| `ReadCurrent` | `(t, s)` | `h` | Read one MIME payload for the supplied revision. A stale revision returns `Error.StaleRevision`. |
| `SetCurrent` | `a(sh)` | `t` | Application-facing operation: replace the global selection; return its new revision. The service consumes each FD before replying. |
| `ClearCurrent` | — | `t` | Clear the current selection and return its new revision. History is retained. |
| `RegisterSession` | — | `s` | Register the calling compositor adapter and return an opaque session token. |
| `UnregisterSession` | `s` | — | Unregister the adapter and stop sending it session notifications. |
| `ImportCurrent` | `(s, a(sh))` | `t` | Import a clipboard change observed in the registered session; return the global revision. The service consumes each FD before replying. |
| `ClearFromSession` | `s` | `t` | Import a clear event from the registered session; return the global revision. |
| `ListHistory` | `u` | `a(tsbxa(st))` | Return up to the requested number of newest entries and their format metadata. |
| `ReadHistoryFormat` | `(t, s)` | `h` | Read one MIME payload from a history entry. |
| `RestoreHistory` | `t` | `t` | Make a history entry current and return the new revision. |
| `DeleteHistory` | `t` | `b` | Delete a history entry and its payloads. |
| `SetHistoryPinned` | `(t, b)` | `b` | Set an entry's pinned state and return the resulting state. |

`a(st)` is an array of `(MIME type, payload byte length)` pairs. `a(sh)` is an
array of `(MIME type, Unix file descriptor)` pairs. The returned `h` is a
read-only Unix file descriptor positioned at the start of the payload. D-Bus
file descriptors keep large image data out of serialized byte arrays.

## Signal

`CurrentChanged(t, s, a(st))` is emitted after an external clipboard change or
a successful `SetCurrent`, `ClearCurrent`, `ImportCurrent`, `ClearFromSession`,
or `RestoreHistory` operation. The second argument is the originating session
token, or an empty string for an application-facing change. Session adapters
ignore changes they originated and publish other revisions to their own
compositors. This prevents clipboard updates from echoing between sessions.

## Rules

- The current selection and history are separate. Clearing the current selection
  does not delete history.
- Setting or restoring current data also creates or refreshes a history entry.
- MIME types are unique within one selection. The service rejects empty or
  duplicate MIME types and invalid descriptors.
- Each selection may advertise at most 32 formats, with a maximum of 64 MiB per
  format and 128 MiB total. The history policy may impose a lower storage cap.
- The initial API operates on the regular clipboard. Primary selection can be
  added as an explicit selection kind without changing the payload model.
- One service instance is shared by sessions of the same user. Other user
  accounts have isolated current selections and histories by default.
- Expected errors use `org.neuzot.Clipboard.Error.*`, including `NotFound`,
  `StaleRevision`, `InvalidFormat`, `TooLarge`, and `BackendUnavailable`.

## Shared metadata

- `ClipboardSnapshot` carries the current revision and MIME/size metadata.
- `ClipboardChanged` carries a snapshot and its originating session token.
- `ClipboardFormatInfo` describes one MIME payload.
- `ClipboardHistoryEntry` describes a history row; callers fetch its payloads
  through `ReadHistoryFormat`.
