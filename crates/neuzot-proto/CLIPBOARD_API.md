# Neuzot Clipboard D-Bus contract

This contract is platform-neutral at the application boundary. One per-user
clipboard service records committed history and a durable current snapshot.
The compositor alone owns its live seat. Each active desktop compositor
registers its own adapter. Local application-to-application
transfers continue directly when the service is unavailable. Payloads are opaque bytes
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
| `ReadCurrent` | `(t, s)` | `h` | Read one MIME payload for the supplied revision. A stale revision returns `StaleRevision`. |
| `SetCurrent` | `a(sh)` | `t` | Application-facing operation: replace the global selection; return its new revision. The service consumes each FD before replying. |
| `ClearCurrent` | — | `t` | Clear the current selection and return its new revision. History is retained. |
| `RegisterSession` | — | `s` | Return a session token bound to the calling D-Bus connection. |
| `RegisterSessionWithRevision` | — | `(s, t)` | Atomically register the connection and return its token and baseline revision. |
| `UnregisterSession` | `s` | — | Invalidate the token for this connection. |
| `GetSnapshot` | `s` | `(t, s, a(st))` | Return the committed revision, originating session and MIME sizes together. |
| `CommitCurrent` | `(s, t, a(sth))` | `t` | Submit the token, pre-transfer revision and complete payloads. Reject a stale revision or an incomplete payload. |
| `ImportCurrent` | `(s, a(sh))` | `t` | Compatibility import against the last revision registered, observed through `GetSnapshot` or committed by this session. |
| `ClearFromSession` | `s` | `t` | Compatibility clear subject to the same revision check. |
| `ListHistory` | `u` | `a(tsbxa(st))` | Return up to the requested number of newest entries and their format metadata. |
| `ReadHistoryFormat` | `(t, s)` | `h` | Read one MIME payload from a history entry. |
| `RestoreHistory` | `t` | `t` | Make a history entry current and return the new revision. |
| `DeleteHistory` | `t` | `b` | Delete a history entry and its payloads. |
| `SetHistoryPinned` | `(t, b)` | `b` | Set an entry's pinned state and return the resulting state. |

`a(st)` is an array of `(MIME type, payload byte length)` pairs. `a(sh)` is an
array of `(MIME type, Unix file descriptor)` pairs. The returned `h` is a
read-only Unix file descriptor positioned at the start of the payload. D-Bus
file descriptors keep large image data out of serialized byte arrays.
Each `(sth)` contains a MIME type, exact nonzero byte count and a completed
regular file or memory-backed file positioned at offset zero.

## Signal

`CurrentChanged(t, s, a(st))` is emitted after an external clipboard change or
a successful `SetCurrent`, `ClearCurrent`, `CommitCurrent`, `ImportCurrent`, `ClearFromSession`,
or `RestoreHistory` operation. The second argument is the originating session
token, or an empty string for an application-facing change. Only explicit
application requests (`SetCurrent`, `RestoreHistory` and `ClearCurrent`) can ask
a compositor to change the live seat. An archive write from a registered
adapter never takes over another seat. A newer external signal interrupts
pending transfers. If a
competing writer wins before its signal arrives, discard the rejected
payload and fetch a fresh snapshot. Never retry stale bytes with a new revision.

## Registration and recovery

An adapter uses `RegisterSessionWithRevision` and subscribes to changes before
its first `GetSnapshot`. On first login the registration revision is the
baseline. A later snapshot includes any change since registration. A
reconnecting adapter keeps its last processed revision across connections.
Only an outstanding local commit retains its previous origin token, so a
lost reply cannot turn the adapter's own write into an external selection.
The adapter pins the source ID before `CommitCurrent` and checks it through
recovery and publication. A copy started while rejection or snapshot replies
are in flight keeps ownership.

## Source lifetimes

The compositor assigns a new local ID for every application offer. A new
offer immediately revokes the previous automatic restore, including when
the new offer is excluded, incomplete or unreadable. A complete nonempty
in-memory transfer for that exact source becomes eligible immediately.
Owner exit can publish these bytes even while the service is unavailable.
Neither a successful archive response nor a failed write changes eligibility.
An empty seat at startup does not imply a request to restore history.
A server-provided selection or an internal mirror never starts an import.

The compositor's serial archive worker uses a bounded queue of at most 32
pending selections and 128 MiB. Under pressure it drops the oldest unsent
entries. Commands retain the pre-transfer revision for CAS. If two transfers
share that revision, only one can commit. Live paste and local restore remain
independent of archive delivery.

## Rules

- The current selection and history are separate. Clearing the current selection
  does not delete history.
- Setting or restoring current data also creates or refreshes a history entry.
- Selecting identical data advances the revision and can reuse one history
  entry. Serving an already committed copy does not advance the revision.
- MIME types are unique within one selection. The service rejects empty or
  duplicate MIME types and invalid descriptors.
- Each selection may advertise at most 32 formats, with a maximum of 64 MiB per
  format and 128 MiB total. The history policy may impose a lower storage cap.
- The initial API operates on the regular clipboard. Primary selection can be
  added as an explicit selection kind without changing the payload model.
- One service instance is shared by sessions of the same user. Other user
  accounts have isolated current selections and histories by default.
- The service currently reports `org.freedesktop.DBus.Error.Failed` with
  details such as `NotFound`, `StaleRevision`, `InvalidSession`, `InvalidFormat`,
  `IncompleteTransfer`, `InvalidSize` or `TooLarge`.

## Shared metadata

- `ClipboardSnapshot` carries the current revision and MIME/size metadata.
- `ClipboardChanged` carries a snapshot and its originating session token.
- `ClipboardFormatInfo` describes one MIME payload.
- `ClipboardHistoryEntry` describes a history row; callers fetch its payloads
  through `ReadHistoryFormat`.
