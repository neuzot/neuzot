# Neuzot development lab

Run from the project root. Nothing starts at login. Kun and other clients can use the same commands.

`tools/lab` launches the standalone Rust crate in `tools/neuzot-lab` through offline, locked Cargo. The lab has its own lockfile. The launcher builds into `~/.cache/neuzot-test/<checkout>/runner` so a different checkout cannot replace the runner between sandbox stages. The runner, sandbox probe, recovery tests and quick Wayland/X11 client check use Rust. The full `gui` stage and the individual `gui-*` stages share the same Python desktop scenarios. Historical run IDs remain readable. A source fingerprint change requires a fresh run.

## Choosing a GUI check

During development, run `tools/lab suites` to see the available stages and their dependencies. Pick one or more matching the behavior you changed. Include the affected crates for their check, Clippy and unit tests. Omit crate names for a GUI-only rerun. Each selected stage starts a private desktop and builds just the programs it needs. Cargo reuses the checkout's build cache. A first build can take much longer than the test itself.

```sh
tools/lab suites
tools/lab run gui-dashboard --goal "Check Git counts and language switching"
tools/lab run neuzot-drawer gui-locus gui-terminal --goal "Check focus and terminal input"
tools/lab run neuzot-file-system neuzot-drawer gui-files --goal "Check local navigation, trash, quick actions and Store recovery"
tools/lab run neuzot-lab --goal "Check the lab runner and evidence rules"
```

A selected stage is partial. Its checkpoint records its own name, duration, log and result. Each stage must produce its own completion marker, expected screenshots at the correct resolution, and an exit code of zero. The desktop test checks the integrity of every PNG before returning. A missing dependency fails an explicitly selected stage. For example, `gui-dashboard` and `gui-search` need `agent-desktop` on the launcher's `PATH`. When it is installed through a shell version manager, use a login shell. `gui-ocr` needs the cached models and `gui-extractor` needs the installed extractor pair. No packages are downloaded.

For final integration, stage the changes and run `neuzot-scm verify <crate> ...` once from the feature checkout. It appends the full `gui` stage. For verification outside SCM use `tools/lab run <crate> ... gui --goal "Acceptance"`. The full stage retains the shared desktop sequence and checks each suite's evidence. It reports optional cases that could not run as `SKIP`. Resolve missing dependencies for the feature under review before claiming coverage. Partial checks cannot authorize integration.

## Other commands

```sh
git status --short -uall
tools/lab status
tools/lab run                         # namespace, Unix socket and private bus probe
tools/lab run neuzot-comp quick --goal "Reproduce X11 focus"
tools/lab run drawer-stress --goal "Measure drawer state latency and resources across restart"
tools/lab run neuzot-comp neuzot-drawer services os gui --goal "Acceptance"
tools/lab status RUN_ID
tools/lab resume RUN_ID
```

Use the run directory basename as RUN_ID. Omitting it selects the most recently updated checkpoint. Give the goal a concrete acceptance criterion. Keep secrets out of goals and logs. For an independent recheck use a new run, inspect the evidence, and check the source diff. A second run uses fresh namespaces and the same build cache.

| Stage | Evidence and scope |
|---|---|
| doctor (always first) | Compares host and child namespaces, checks device and environment separation, exercises Unix bind/connect/data and a private session bus. |
| One or more crate names | Calls `tools/verify.sh` with GUI deferred. Invariants, locked check, Clippy and tests. Use `neuzot-lab` for the runner's separate manifest. See `out/{invariants,check,clippy,test}.log`. |
| `gui-*` | Individual feature checks listed by `tools/lab suites`. Each has its own `out/neuzot-gui-*/` directory with PNGs, `run.log`, `xvfb.log` and `exit-code`. |
| `gui-files` | Uses agent-desktop, gio, wl-copy and wl-paste inside Xvfb. Checks a private home, trash and Store daemon. The opener and shell are probes that record the path and working directory. |
| quick | Rust and Zenity, real nested compositor, native and X11 client mapping, focus, capture, close and exit. Partial GUI coverage only. |
| drawer-stress | Optional private Xvfb check. Simulates delayed, lost and busy replies, rejects duplicate actions and recovers a stale socket after terminating a test child. At 1280×800 and 5120×2160, checks 20 focus switches, 100 sequential reads (median, p95, max), 8 clients × 10 concurrent reads, and 12 full close/open cycles. Checks IPC while a mock microphone command waits, then verifies the real idle daemon creates a lock surface on the private 5K display without submitting credentials. Tracks RSS, FDs, threads and the exact clipboard watcher lifetime. More than two additional FDs or threads after warmup or a surviving watcher fails the check. RSS is reported for comparison because renderer allocations vary. Requires xdotool and grim. |
| gui | Full `tools/verify-gui.sh` including PTY, input, rendering and shell. Inspect `out/neuzot-gui-*/{run.log,xvfb.log,exit-code}` and relevant PNGs. Check PASS markers for optional OCR and AT-SPI cases. With cached models, the popup runs cold and warm OCR against a synthetic wallpaper via real grim on the private display. |
| services | Locked build and existing private-bus Store, Clipboard registration, Tray, Notifications and Portal checks. |
| os | Static OS image recipe, unit and session checks. No boot, install, user manager changes or hardware tests. |

## Execution and recovery

- Each stage gets a new Bubblewrap PID, IPC, network and mount namespace with private temporary storage, home, /run and synthetic /dev. No live bus, display, input devices, GPU, SSH agent or host network. Only the dedicated Cargo target and current evidence directory persist as writable mounts. Project inputs (including untracked files) are read-only. The OS disk image directory is masked. Cargo is offline. The test desktop uses Xvfb, Mesa and Lavapipe.
- The sandbox is for trusted local development. It shares the kernel, installed /usr, selected configuration files, Rust toolchain and registry, and reuses build outputs. Do not use for hostile code. Use a disposable VM for kernel, real session startup, DRM or privileged integration work. Never send test input to the live session.
- One run per checkout, up to six Cargo jobs and six test threads here. Use `--timeout SECONDS` per stage (default 1200). A normal check failure still allows independent stages including GUI. Isolation failures, interruptions and timeouts stop the run. No silent host fallback or retries. Read the first failure in the log before resuming.
- Atomic `state.json` in `~/.local/state/neuzot-lab/<checkout>/<run>/` records the goal, HEAD, input fingerprint, ordered stages, attempts and timings. Resume probes isolation again, retains passed stages on unchanged inputs and retries incomplete work, at most three failed attempts per stage per run. After edits or changes to system dependencies start a new run. A fingerprint detects changed source at completion, it is not an immutable snapshot. Keep edits out of an active run.
- Inspect the last successful marker, stderr, Rust backtrace and screenshots. For native crashes use `coredumpctl --since ... --until ... list /usr/bin/Xwayland` in the exact test interval, then inspect only the matching test PID. Do not export live-session dumps. Logs can contain test content. Retain useful runs and remove only finished run directories and idle lab targets under `~/.cache/neuzot-test/<checkout>/target` when appropriate. Keep the sibling xvfb package.
- If namespace creation or socket access is denied, preserve the doctor log and request an authorized execution context. No policy changes or privileged helper. Missing dependencies need a provisioned local registry matching Cargo.lock, rustup toolchain with Clippy, Bubblewrap, Bash, jq and project native libraries. Quick needs Zenity, Xvfb, Xwayland, wayland-info and grim. The full GUI suite and the individual `gui-*` stages require Python 3, PyGObject and Pillow. Other GUI prerequisites are listed in `tools/verify-desktop.sh`. This host supplies Xvfb, xvfb-run and xdotool from `~/.cache/neuzot-test/xvfb` and x86_64 Mesa ICDs. Optional agent-desktop, cached OCR models and the installed neuzot-extractord / neuzot-extract pair add coverage. Optional executable and model mounts are read-only and limited to stages that use them. The extractor uses a private socket and test text.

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
