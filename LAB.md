# Neuzot development lab

Run from the project root. Nothing starts at login. Kun and other clients can use the same commands.

`tools/lab` launches the standalone Rust crate in `tools/neuzot-lab` through offline, locked Cargo. The lab has its own lockfile. The launcher builds into `~/.cache/neuzot-test/managed-v1/<checkout>/runner` so a different checkout cannot replace the runner between sandbox stages. The runner, sandbox probe, recovery tests and graphical checks (`quick`, `extractor-gui`, `memo-markdown`, `memo-formats`, `desktop-state`, `session-recovery`, `drawer-stress`, `keyhub-gui`, `native-ime`, `notify-osd`) use Rust. Historical run IDs remain readable. A source fingerprint change requires a fresh run.

## Where checks live

Keep the runner and scenarios that exercise several components in [tools/neuzot-lab](tools/neuzot-lab/). For example, [extractor-gui](tools/neuzot-lab/src/quick/extractor.rs) drives the compositor, text extractor and translation popup together and checks the resulting screenshots and command logs.

The [keymap generator](tools/neuzot-keymap/README.md) runs in its own Cargo workspace. The extractor test builds it separately, adds two shortcuts to a temporary keymap and installs the generated JSON only in the Lab home. Run `tools/lab run neuzot-input neuzot-keymap extractor-gui` to check the shared collision rules, generator and popup together.

Keep tests for one application in its own package. The [extractor tests](apps/neuzot-text-extractor/tests/) cover IPC, terminal selection and browser integration. Its [desktop fixture](apps/neuzot-text-extractor/integration/desktop.sh) sets up shortcuts and a local translator inside the lab. Run logs and screenshots stay in the local [run directory](#execution-and-recovery).

## Build cache

Each launch takes a shared lock on its checkout directory before starting Cargo. It keeps the current checkout and up to two other idle checkouts, newest first, with a combined 12 GiB budget for those two measured by `du -skx`. This estimate can exceed physical usage on compressed or reflinked filesystems. Active checkouts are exempt until a later launch. Only `runner` and `target` in the managed directory are evicted. Empty checkout directories remain as lock anchors. Legacy caches, Xvfb and run evidence are untouched. Older checkouts need the updated launcher and lab code to participate.

The lab disables incremental compilation and uses line tables for debug locations. Ordinary Cargo builds outside the lab keep their own settings. Run `bash tools/test-lab-cache.sh` for a disposable retention and locking test.

## Choosing a check

During development, run `tools/lab suites` to see the available stages. Include the affected crates for their check, Clippy and unit tests. Cargo reuses the checkout's build cache. A first build can take much longer than the test itself.

```sh
tools/lab suites
tools/lab run neuzot-lab --goal "Check the lab runner and evidence rules"
```

For final integration, stage the changes and run `neuzot-scm verify <crate> ...` from the feature checkout.

## Other commands

```sh
git status --short -uall
tools/lab status
tools/lab run                         # namespace, Unix socket and private bus probe
tools/lab run neuzot-comp quick --goal "Reproduce X11 focus"
tools/lab run neuzot-text-extractor extractor-gui --goal "Read a GTK selection and pointer word through the popup with a local translator"
tools/lab run neuzot-comp session-recovery os --goal "Recover the desktop after clean exit and compositor loss"
tools/lab run neuzot-formats neuzot-drawer memo-formats --goal "메모 데이터·코드·프로토콜과 Mermaid 검증"
tools/lab run neuzot-drawer memo-markdown --goal "메모 Markdown 수정·프리뷰 및 기존 저장과 입력 동작 검증"
tools/lab run native-ime --goal "Verify real native Wayland Fcitx, preedit and key forwarding on synthetic text"
tools/lab run desktop-state --goal "Check desktop subscriptions, device writes and recovery"
tools/lab run drawer-stress --goal "Measure drawer state latency and resources across restart"
tools/lab run notify-osd --goal "Verify isolated notifications and on-screen feedback"
tools/lab run keyhub-gui --goal "Switch away from the native vault prompt and cancel in Korean and English"
tools/lab run neuzot-comp neuzot-drawer services os --goal "Acceptance"
tools/lab status RUN_ID
tools/lab resume RUN_ID
```

Use the run directory basename as RUN_ID. Omitting it selects the most recently updated checkpoint. Give the goal a concrete acceptance criterion. Keep secrets out of goals and logs. For an independent recheck use a new run, inspect the evidence, and check the source diff. A second run uses fresh namespaces and the same build cache.

| Stage | Evidence and scope |
|---|---|
| doctor (always first) | Compares host and child namespaces, checks device and environment separation, exercises Unix bind/connect/data and a private session bus. |
| One or more crate names | Calls `tools/verify.sh`. Invariants, locked check, Clippy and tests. Use `neuzot-lab` and `neuzot-keymap` for the standalone tools under `tools/`. See `out/{invariants,check,clippy,test}.log`. |
| quick | Rust and Zenity, real nested compositor, native and X11 client mapping, focus, capture, close and exit. A GTK3 helper (Python 3 and libgtk-3) checks the compositor IM policy reaches X11 but not native Wayland. Does not test IME composition. |
| extractor-gui | Runs the extractor daemon and mouse popup on private Wayland and D-Bus. Lab-only Ctrl+Shift+Space and Ctrl+Space must send the pointer word and selection from a GTK3 label to a local `trans` stub exactly once each. Checks independent keyboard focus and an unchanged popup on empty selection. Direct PRIMARY reads and OCR captures fail this check. Inspect `word.png`, `empty.png`, `selection.png`, `commands` and `translations` under `out/neuzot-gui-*/`. Requires Xvfb, xdotool, Zenity, grim, PyGObject, GTK3 and AT-SPI2. |
| memo-formats | Opens synthetic files for all 20 memo formats in the same isolated graphical environment as `memo-markdown`. Checks automatic and explicit formats, exact file bytes after folding, formatting, undo and error recovery, Fcitx Hangul, fenced blocks, protocol previews and Mermaid diagrams across theme changes. Checks for unexpected requests using a private loopback listener. See `out/neuzot-gui-*/` for the screenshots, log and saved documents. |
| memo-markdown | Starts `neuzot-memo` and a private Drawer on a nested desktop with synthetic UTF-8 files in `NEUZOT_MEMO_DIR`. Checks mode changes, preview write protection, a task toggle, link dispatch to a local recorder, raw search, selection, toolbar, scroll, real Fcitx Hangul, clipboard and GTK file drop, and preferences across a private Drawer restart. After removing a reference, opens a second memo sharing the image in dark and light themes. A reachable loopback listener detects any attempt to fetch its HTTP image. Inspect `out/neuzot-gui-*/` for screenshots, Wayland logs, `unchanged.md`, `checked.md`, `images.md`, `removed.md`, `memos/공유.md` and `preferences.json`. Requires Xvfb, xdotool, grim, wl-clipboard, Fcitx5 with Hangul, GTK3 with PyGObject and the image decoder. |
| native-ime | Real Fcitx with Hangul addon and GTK3 editor (PyGObject), isolated Wayland seat/private D-Bus. Two synthetic text fields, protocol traces, exact punctuation/English and shortcut delivery. Does not check XWayland or Electron. |
| session-recovery | Private Wayland and X11 clients, GIO desktop entries, clean logout, early and late client identification, SIGKILL of a nested compositor and deliberate window closure. Checks the checkpoint, placement, focus, launch count and distinct decoded frames against both logs. Inspect `out/neuzot-gui-*/logout.png` and `crash.png`. Requires Xvfb, xdotool, Zenity, GIO and grim. |
| desktop-state | Two nested Wayland desktops share one private bus and Store. Checks an open notification, a late KeyHub prompt, Drawer appearance and geometry, window focus and moves, and session separation. Separates CSS palette edits from GTK mode changes and counts color-scheme probes. Measures compositor `clients` requests over five one-second idle intervals after a positive control. Fake wpctl and brightnessctl record writes, and an OSD socket counts feedback. Stops Store, checks direct actions and wl-copy/wl-paste, and verifies that an open drawer receives pending theme changes only on recovery without replay. Requires Xvfb, Zenity, xdotool, grim, Python 3, wl-clipboard, notify-send, gsettings and gdbus. |
| notify-osd | Uses a private bus and nested Wayland desktop. Verifies banner replacement, dismissal, on-screen feedback, keyboard focus, history and recovery. Uses the native-ime fixture and Fcitx5 development headers to build and exercise the Korean/English input mode adapter. |
| keyhub-gui | Runs `neuzot-keyhub vault create` in fresh Korean and English profiles on private Wayland. Checks the sibling prompt process, keyboard focus after clicking another window and back, a localized title, and Esc cancellation. Requires both KeyHub binaries, Xvfb, xdotool, grim and the existing Zenity reference client. |
| drawer-stress | Optional private Xvfb check. Simulates delayed, lost and busy replies, rejects duplicate actions and recovers a stale socket after terminating a test child. At 1280×800 and 5120×2160, checks 20 focus switches, 100 sequential reads (median, p95, max), 8 clients × 10 concurrent reads, and 12 full close/open cycles. Checks IPC while a mock microphone command waits, then verifies the real idle daemon creates a lock surface on the private 5K display without submitting credentials. Tracks RSS, FDs, threads and the exact clipboard watcher lifetime. More than two additional FDs or threads after warmup or a surviving watcher fails the check. RSS is reported for comparison because renderer allocations vary. Requires xdotool and grim. |
| services | Locked build and existing private-bus Store, Clipboard registration, Tray, Notifications and Portal checks. |
| os | Static OS image recipe and unit checks, then the real recovery and background job scripts with a mock user manager in a private profile. No boot, install, user manager changes or hardware tests. |

For logout survival, use a disposable VM with the target image. Start a named job, record its `MainPID` and `InvocationID` with `systemctl --user show neuzot-job-NAME.service`, then log out of every session for that account. After login, verify both values and check that its output advanced during the gap. Repeat after terminating only the guest compositor. Stop the test job and discard the VM. The isolated `os` stage alone cannot establish process survival.

### KeyHub prompt evidence

The test types only `labdummy` and never submits. Zenity supplies the unrelated window used for switching. The compositor must report the native `neuzot-keyhub-prompt` child of the tested CLI under the pointer. Esc must close it, restore focus to the other client and return CLI status 2 without creating `$XDG_DATA_HOME/neuzot/keyhub-personal/vault`.

Inspect `out/neuzot-gui-*/keyhub-ko.png` and `keyhub-en.png` in the stage directory. The runner checks for `금고` or `vault` in the corresponding window title and binds both decoded 1280×800 captures to the pixel hashes in both logs. Missing, blank, truncated or identical captures fail. Review the screenshots for the actual wording and layout. This stage does not test successful vault creation or unlocking.

## Execution and recovery

- Each stage gets a new Bubblewrap PID, IPC, network and mount namespace with private temporary storage, home, /run and synthetic /dev. No live bus, display, input devices, GPU, SSH agent or host network. Only the dedicated Cargo target and current evidence directory persist as writable mounts. Project inputs (including untracked files) are read-only. The OS disk image directory is masked. Cargo is offline. The test desktop uses Xvfb, Mesa and Lavapipe.
- The sandbox is for trusted local development. It shares the kernel, installed /usr, selected configuration files, Rust toolchain and registry, and reuses build outputs. Do not use for hostile code. Use a disposable VM for kernel, real session startup, DRM or privileged integration work. Never send test input to the live session.
- One run per checkout, up to six Cargo jobs and six test threads here. Use `--timeout SECONDS` per stage (default 1200). A normal check failure still allows independent stages including GUI. Isolation failures, interruptions and timeouts stop the run. No silent host fallback or retries. Read the first failure in the log before resuming.
- Atomic `state.json` in `~/.local/state/neuzot-lab/<checkout>/<run>/` records the goal, HEAD, input fingerprint, ordered stages, attempts and timings. Resume probes isolation again, retains passed stages on unchanged inputs and retries incomplete work, at most three failed attempts per stage per run. After edits or changes to system dependencies start a new run. A fingerprint detects changed source at completion, it is not an immutable snapshot. Keep edits out of an active run.
- Inspect the last successful marker, stderr, Rust backtrace and screenshots. For native crashes use `coredumpctl --since ... --until ... list /usr/bin/Xwayland` in the exact test interval, then inspect only the matching test PID. Do not export live-session dumps. Logs can contain test content. Retain useful runs and remove only finished run directories and idle lab targets under `~/.cache/neuzot-test/managed-v1/<checkout>/target` when appropriate. Keep the sibling xvfb package.
- If namespace creation or socket access is denied, preserve the doctor log and request an authorized execution context. No policy changes or privileged helper. Missing dependencies need a provisioned local registry matching Cargo.lock, rustup toolchain with Clippy, Bubblewrap, Bash, jq and project native libraries. Quick needs Zenity, Xvfb, Xwayland, wayland-info and grim. This host supplies Xvfb, xvfb-run and xdotool from `~/.cache/neuzot-test/xvfb` and x86_64 Mesa ICDs.

## Kun workflow

Read SPEC.md and applicable project guidance. Use Fast Context for scoped discovery. Keep the owner responsible for dependencies, acceptance and final verification. Delegate independent reading or disjoint work only when it saves time. Give each worker a scope, base revision, acceptance check and limits. Ask for file/line evidence, changed paths, failing stage, run ID and residual risks. Verify the worker can see required files. This checkout hides untracked files in default Git status and a HEAD worktree omits essential inputs. Never overwrite local changes to reconcile workers. A denied worker has no independent verdict. Follow the existing big-pickle restriction. Keep the lab local to this project.

## Why these choices

- [OpenAI harness engineering](https://openai.com/index/harness-engineering/) and [Anthropic long-running agents](https://www.anthropic.com/engineering/effective-harnesses-for-long-running-agents) motivate short project instructions, executable checks and durable progress records.
- [Scaling agent systems](https://arxiv.org/abs/2512.08296) and [Anthropic's production orchestrator](https://www.anthropic.com/engineering/multi-agent-research-system) describe coordination costs and task-dependent benefits. Reuse Kun and serialize builds sharing a Cargo lock. Parallel reading is cheaper than parallel cold builds.
- [SWE-agent](https://arxiv.org/abs/2405.15793) and [Cloudflare Code Mode](https://blog.cloudflare.com/code-mode-mcp) motivate a small command interface with local aggregation. No global skill, model-specific protocol or new MCP service is necessary.
- [SWE-bench evaluation](https://www.swebench.com/SWE-bench/guides/evaluation/) and [agent evaluations](https://www.anthropic.com/engineering/demystifying-evals-for-ai-agents) inform separate outcome checks, retained traces and repeated trials. These local smoke runs do not estimate general agent success rates.
- [Bubblewrap's isolation model](https://github.com/containers/bubblewrap/blob/main/README.md) makes the calling program responsible for mount and namespace choices. An isolated network also separates abstract X11 sockets. The on-demand lab uses installed tools and avoids a resident VM.

## Rust migration checks on 2026-12-14

The Rust CLI read run `20261214-133052-uhlw9fs4` from the previous runner. In run `20261214-134029-hGn3Ajad` a one-second limit interrupted quick after OS passed. Resume repeated doctor, reused the OS result and passed quick in 3.903 s. Both attempts are in the checkpoint. A concurrent launch was refused while the full suite held the lock.

Rust run `20261214-134038-U3J7vXRi` passed doctor, 44 compositor tests, 2 input tests, services, OS and full GUI (192.436 s, exit 0, 32 PASS lines, 116 PNG files). The standalone crate passed formatting, Clippy with warnings denied and all five regression tests.

## Original baseline and validation on 2026-12-14

Fedora 45, live Neuzot Wayland session, 12 logical CPUs, 31 GiB RAM, about 160 GiB free at start. Rust 1.100.1, Bubblewrap 0.13.1, Xwayland 24.1.15. Checkout 1765ea4 with 132 tracked changes and 342 initially hidden untracked files. Evidence below lives under `~/.local/state/neuzot-lab/800b0df26a48/` unless otherwise indicated.

| Experiment | Observation |
|---|---|
| Before edits | Cold isolated `tools/verify.sh neuzot-comp` with GUI deferred took 44.84 s and passed all four gates. Git's optional diff failed because the worktree metadata was hidden. The lab now keeps Git on the host. |
| GUI baseline | Original full smoke in a private Bubblewrap display failed after 213.50 s including build and Cargo lock wait. Xwayland aborted at startup. The suite only failed at the X11 check after 19 PASS lines. See `~/.cache/nz-baseline-JAiR3t/gui.log`. |
| Diagnosis and fix | Test PID 58007 at 13:24:31 KST showed a GLX probe entering libnvidia-egl-gbm via libEGL_nvidia. Restricting driver manifests inside the lab to Mesa and Lavapipe restored X11. No production driver change. |
| Full run 20261214-132632-r6a21krx | Six stages passed. Full GUI 192.807 s, exit 0, 32 PASS lines and 116 PNGs checked with Pillow. Visual spot checks included Control Center and quick clients. CPU samples over 187 seconds reached about 10.42 cores and 2473 MiB summed RSS. These process-tree estimates can double count shared pages and miss short-lived processes. |
| Timeout 20261214-133021-b8hs710_ | A one-second deadline stopped quick after OS passed. Resume repeated doctor and completed quick in 4.239 s. The previous failure remains recorded. Concurrent launch was refused during the full run. |
| Warm run 20261214-133030-6kc1ovg8 | Six stages via one CLI call. Compositor 44 tests in a 0.405 s crate gate, input 2 tests in 0.448 s, services 0.392 s and quick 4.254 s. Summary 205 bytes versus 6033 bytes of stage logs, excluding individual Cargo logs. |
| Final repeat 20261214-133052-uhlw9fs4 | Fresh namespaces after runner edits. Doctor, both crates, OS and services passed. Full GUI 192.859 s, exit 0, 32 PASS lines, all 116 PNGs verified. Final input digest matched. Separate mount inspection confirmed read-only sources, toolchain and registry, hidden host home and OS image, Mesa-only EGL and Lavapipe-only Vulkan discovery in the standard vendor directories. |

Run `tools/lab run neuzot-lab` for Rust regression tests covering recovery, stale input rejection, retry limits, invalid paths and stages, result aggregation and GUI evidence. The lab target occupied about 12 GiB. No resident lab service. The shared host target was already 67 GiB and remains separate.

The quick test narrows coverage to deliver earlier feedback. Cold and warm times are not controlled speedups. Kun retrieval took 33 s and 11 internal calls. An independent worker had only inherited excerpts and was denied fresh reads. No independent code-review signoff, token counts, worker speedup or population-level task completion estimate. The historical socket denial was not reproducible from this launcher. A different client sandbox may still deny it. Private desktop logs include unavailable PipeWire, portal and bus warnings, transient drawer replies and Pillow deprecations. No real audio, GPU, boot, full-workspace or live-session acceptance is implied.
