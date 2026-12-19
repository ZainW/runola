# First frame and GPU takeover on Linux

The 453 ms result was a headless GPU benchmark. In an opaque Wayland window the
CPU paints the whole first frame. GPU initialization can run concurrently, and
the application can accept input before the first GPU buffer arrives. The most
expensive **window** delays here were synchronous service calls.

### Real window, e7be3b2 → 370bf42

| Spawn to, ms (12 alternating pairs per cache state) | Before, median (min–max) | After, median (min–max) |
|---|---:|---:|
| **First complete window, warm** | **25.49 (23.74–27.71)** | **22.36 (21.04–23.20)** |
| GPU takeover, warm | 47.34 (44.96–49.86) | 44.39 (43.26–44.90) |
| **First complete window, fresh graphics caches** | **24.97 (23.91–26.23)** | **22.38 (21.86–23.55)** |
| GPU takeover, fresh graphics caches | 118.60 (114.41–121.94) | 117.70 (115.71–122.72) |

All 48 first buffers used shared memory. First paint was earlier in all 12
pairs under each condition (one-minute load 6.39–13.77). The warm median
dropped 3.14 ms, less than the 3.96 ms spread before, so `--compare` flags
it as **within noise** even though the ranges don't overlap. The fresh-cache
delta of 2.59 ms clears that rule. The GPU arrived 21.94 (21.31–23.20) ms
after the first frame warm and 94.67 (93.42–99.77) ms later fresh, measured
within each process. The CPU frame stays visible in the meantime.

## Reproduce the window comparison

On Linux build each revision with `cargo build --locked --release -p runola`,
copy `target/release/runola` to the corresponding path below, then run:

```sh
cargo build --locked --release -p runola-cli --example bench
python3 -I scripts/perf-wayland.py target/before target/after \
  --runs 12 --check-detection --out target/wayland
scripts/perf.sh --compare target/wayland/before.json target/wayland/after.json
```

Use a short private `TMPDIR` on a filesystem with space for the library and
caches. Sway needs a working headless GLES2 renderer and render node. `--tools`
accepts a private prefix containing `bin/sway` and `lib`; it applies only to the
compositor. No system installation was needed here. The script creates a new
HOME, XDG directories, runtime sockets, disabled keyring and inaccessible buses.
It runs the **release executable**, not a test entry point, with 600 generated
meetings (newest two hours), onboarding complete, updates disabled and no
restored selection. No session display, microphone, service or user library.
The optional check gives the after binary a silent audio socket and requires
a buffered commit before the watcher connects. It failed on the old binary.

Each process is new, OS files warm. One untimed pair primes caches. Each round
reverses binary order; cold means a new application `XDG_CACHE_HOME`, not a
page-cache flush or a new compositor. `uptime` was captured before runs on the
shared host (Ryzen AI MAX+ 395, Radeon 8060S, RADV STRIX_HALO). Results are
medians (min–max), milliseconds unless noted. The [before](raw/wayland-before.json)
and [after](raw/wayland-after.json) reports support `--compare`. Additional
[trial columns](raw/launch-trials.json) are grouped by experiment and binary,
in round order; `load` is the one-minute average. Instrumented and uninstrumented
times are separate. Do not sum medians or overlapping stages. Trial labels:
`astra-app` e7be3b2, `app-single` e0eee3d, `app-watcher` 35c584e, `app-tray`
919f8ed, `app-keys` fb4eaa1, `app-final` bbe5634, `app-local` decf405 and
`app-pending` 370bf42. `stage…` builds include timing marks, `mock-…` builds
include a keyring delay. `astra-base` and `test-final` are release test binaries.

The earlier comparison at bbe5634 is retained under `earlier-window`. In that
set, warm first frames were 25.67 (24.56–27.87) → 22.71 (22.12–28.35). One cold
pair missed the one-second GPU observation window before and reached first
paint at 434 ms after. The cause wasn't established. The script now allows
two more seconds when no DMA-BUF creation was observed. A missing GPU
observation reduces the sample count and never counts as zero.

Sway's `WAYLAND_DEBUG=server` timestamps use UTC wall time, matched against
the parent just before `Popen`. Follow the main xdg surface, skip its empty
commit, identify the attached wl_shm buffer, then the first linux-dmabuf
buffer. No image readback on this path. A frame callback indicates compositor
progress, not physical scanout. The virtual output runs at 1240×820, 60 Hz;
a physical monitor could add a refresh interval or more. In a separate N=10
baseline the empty commit → configure took 0.014 (0.012–0.138), configure →
ack 9.93 (9.00–10.85) including drawing, and commit → callback 0.93 (0.76–1.14).
The native swapchain was four BGRA8 images, mailbox, created in 0.35 (0.31–0.51).

### Independent baseline, e7be3b2

| Window, N=10 each | First complete buffer | First GPU buffer |
|---|---:|---:|
| Automatic | 25.38 (24.87–28.44) | 48.13 (46.75–52.94) |
| Empty caches | 26.69 (25.86–34.49) | 130.55 (124.76–155.63) |
| Restore newest meeting | 32.05 (29.99–52.04) | 55.77 (51.45–79.77) |
| GPU from the start | 34.24 (31.81–47.38) | same |
| RADV override | 27.26 (24.36–33.97) | 49.86 (46.46–57.74) |
| CPU only | 18.48 (17.12–21.00) | none |

Fable observed about 50 ms to a complete window on Xvfb (N=7), where no DRI3
GPU presentation was available. These are different displays and endpoints.
On Sway a virtual pointer selected Retro 599 and opened More. `grim` captures
showed the sidebar, selected meeting, menu layout and commands corresponding
to `rv scene menu-more`; the generated meeting has different text, transcript
visibility and available actions. Before/after Home captures for the scan change
and the final headless More PNG and element tree matched their originals byte
for byte. No visible handover failure on GLES2; Pixman showed the CPU frame
but could not exercise GPU handover. This is not a physical-display jank test.

## What blocked the UI

Private session `dbus-daemon` with no service directories, or no bus; no
system bus. A local `connect` interposer logged thread name, PID, path and
wall time. It slept 300 ms immediately before the designated AF_UNIX connect,
independently for `runola-detect`, `blocking-1` (ksni), `rune-notify`,
`rune-appearance` or the `runola-pipewire` capture socket. Also tested a
listening PipeWire socket accepting connections without replying. Confirmed
thread attribution with `strace -r -f -T -e trace=connect,openat,flock,futex,sendmsg,recvmsg`.
The delay is a sensitivity test, not a claim about normal service latency.
Each row compares successive changes in alternating order.

| Condition | N per side | First complete frame before → after | Wait and disposition |
|---|---:|---|---|
| Watcher, delayed connect | 5 | 328.49 (326.99–332.23) → 24.66 (24.00–25.21) | 302.01 in watcher startup → worker after presentation |
| Watcher, accepts but silent | 5 | 25.89 (24.44–27.09) → 24.58 (22.21–25.04) | 1.31; readiness precedes replies |
| Watcher, no audio or bus | 5 | 24.06 (23.20–28.74) → 23.65 (22.37–25.58) | 1.44; manual recording still available |
| Empty bus, watcher | 5 | 26.11 (24.70–26.56) → 23.71 (22.53–26.06) | 1.82 |
| Tray only delayed | 5 | 328.73 (328.14–330.29) → 24.07 (23.70–25.15) | ksni waited ~301 → worker after presentation |
| Notification bus delayed | 5 | 24.12 (23.78–24.66) → 23.72 (22.55–24.52) | ~0.07 to install; already asynchronous, Linux worker now starts after presentation |
| Empty bus, tray | 6 | 24.23 (23.03–26.66) → 24.07 (22.65–25.90) | 0.79 for absent tray |
| Appearance only delayed | 5 | 115.32 (114.05–117.43) → 115.37 (115.02–117.80) | Rune's ~100 ms deadline overlaps setup; Fable owns the cached appearance fix |
| Slow key lookup, Soniox selected | 6 | 327.61 (325.46–331.78) → 23.73 (22.41–25.80) | 300 → worker, first lookup at 25.50 after spawn |
| Slow key lookup, onboarding | 5 | 332.26 (326.01–334.84) → 27.35 (25.90–28.24) | first lookup at 28.81; local server probes blocked, empty executable path |
| Held settings lock, key in file | 6 | 315.47 (315.07–316.54) → 24.79 (22.75–26.16) | ~290 remaining at setup → migration on worker |
| `--start`, delayed capture | 6 | 330.55 (328.26–331.90) → 23.56 (22.32–24.33) | capture started connecting at 27.29; status request at +100 ms took 217.03 → 0.55 |

Delaying **all** bus connects first exposed two serial waits: 628.89 → 326.59
after moving detection (N=5), then 327.39 → 114.85 after moving the tray (N=6).
The appearance timeout became visible only after both were gone. With slow
services the CPU and GPU can both have time to initialize before the first
frame; the timings above follow the first buffer regardless of renderer.

For ordering, the traced empty-bus launch at e0eee3d committed at 76.59 ms:
notification, detection, PipeWire and tray connections began at 9.69, 25.29,
26.81 and 50.91. At bbe5634 the commit was at 57.78, then notification 63.57,
tray 66.40, detection 76.04 and PipeWire 83.62. Rune appearance still connected
at 6.83. These are individual traced processes, not benchmark timings.

The keyring test used an otherwise identical pair of release builds with a
one-shot 300 ms sleep inside the disabled keyring's first `get`, **never** a
real secret service. An onboarded local configuration without secrets or a
pending remote cleanup performed no lookup. With an empty library and live
transcription off, `--start` reached the capture socket in 327.80 (325.76–407.22)
→ 23.59 (21.90–25.05) after dropping an unnecessary credential lookup, N=6.
An empty Soniox journal and an environment-only Soniox key each went from
six launches with a lookup to zero of six. For migration a separate process
held `.config.toml.lock` for 300 ms from spawn. The launch snapshot applies
`RUNOLA_LIBRARY` but does not inject environment credentials into editable
fields. Walkthrough discovery and key-dependent checks start after presentation.
Recovery reserves jobs during the scan; the worker reloads them afterwards.
Unsaved note recovery reads files without waiting on the writer lock. Claim
probes and listener ownership use nonblocking locks. Selecting a microphone
lists devices in Settings, not Home. In update-enabled builds the first poll
clears local staging files and arms a timer. The automatic check runs on a
worker after 20 s. A `RUNOLA_UPDATES=1` build with an interposed resolver
sleeping 300 ms then returning failure committed at 25.82 ms; `runola-update`
first called the resolver at 20,032 ms (one ordering check, no network).

The control socket remains an intentional gate: with a listener that replied
after 300 ms a second process exited in 304.19 → 303.56 ms, and with its
ownership lock held in 3.38 → 3.46 ms (N=5). No second xdg surface. On the
ordinary path the missing socket check cost ~0.05 ms. An update relaunch can
also wait specifically for its predecessor (15 s cap); skipping it risks
forwarding to the exiting process. Windowless `service` started and quit via
control with no window. On a private PipeWire graph with only a null sink
and virtual mic, stop during a delayed start cancelled it, a duplicate start
was refused, and a subsequent launch recorded and stopped normally. A close
at +140 ms during a 300 ms connection delay used to quit before capture.
After counting pending work when closing, 5/5 kept recording with no window
versus 0/5 before. First buffers: 19.70 (19.11–21.27) → 19.82 (18.56–20.70),
empty libraries. A separate interrupted synthetic meeting triggered recovery
and a partial model download during testing. The partial file was removed;
the paired checks used fresh libraries, a blocked network and an unwritable
model path.

## Where the remaining time goes

Separate release copies logged monotonic marks around `main`/`setup` and
dumped Rune marks on a later poll. App times before `app.run()` (ms): argument
handling ~0.20, control ~0.05, window state ~0.09, notification setup ~0.08,
listener ~0.10. Rune took ~8.9 more to enter Runola's setup. The gap from
Rune's `app.setup` mark to actual callback entry was 6.37 (4.29–8.20)
in a 20-run instrumented control; it is not library work. With the old
setup, disabled keyring config cost ~0.10, watcher ~1.5, and tray ~0.16.
Starting the overview indexer cost ~0.02; the search worker starts only
for a query. Selecting the newest meeting added about 2 ms within setup.

| Native stage, after sharing the scan, N=20 | Median (range) | Owner |
|---|---:|---|
| Window creation | 0.88 (0.66–1.07) | Rune/Wayland |
| Window created → first layout complete, including view | 8.26 (7.48–9.05) | Runola/Rune |
| Masks | 0.28 (0.26–0.32) | Rune |
| CPU paint after masks | 0.30 (0.25–0.34) | Rune |
| Paint → present mark | 0.015 (0.010–0.022) | Rune |
| Present → input ready | 0.038 (0.022–0.070) | Rune |

Text metrics in that frame: 42 shapes, 255 glyphs, 2.90 ms shaping, 0.72 ms
outlines, 0.82 ms rasterization (nested). For Rune work, investigate the
pre-callback gap and first layout rather than tuning the GPU for first paint.
CPU-only was faster but would give up handover. No Rune policy change here.

**Library scan.** `strace` counted 2,400 → 1,800 `meeting.json` opens across
a launch including background overview and retention. Reusing the sidebar
snapshot removed 600. Read plus recovery 3.48 (2.88–4.39) → 2.09 (1.89–2.94)
at 600 and 13.46 (11.05–20.02) → 8.50 (7.37–13.48) at 3,000; faster in all
20 pairs at each size. First commits were 27.63 (25.80–62.93) → 24.84
(22.81–42.54) at 600 and 43.12 (37.88–61.01) → 35.01 (32.54–50.45)
at 3,000. Faster in 18/20 and 17/20 pairs, respectively, but the ranges overlap.
Reusing loaded config alone was inconclusive
(24.33 → 24.32, N=12); the reason to avoid full loads is the keyring wait.
Overlapping the watcher with the scan saved ~1 ms in setup (N=20) but still
waited on slow connections. Deferring retention two seconds produced
24.85 → 24.21 (N=20, overlapping); dropped.

## Why headless waited for the GPU

For a cross-check, ten alternating warm runs per binary and renderer using
`scripts/perf.py`'s `window(..., "start")` on the same revisions:

| Headless spawn to readback, 600 meetings | Before | After |
|---|---:|---:|
| CPU painter (`RUNE_CPU_FIRST=only`) | 21.02 (19.41–22.42) | 19.08 (18.63–20.67) |
| Headless, waits for GPU | 459.50 (442.73–483.14) | 456.39 (439.27–475.68) |

The CPU test's library open took 3.91 (3.56–5.13) → 2.79 (2.23–3.09).
It used to connect the watcher in `Engine::open`. It never ran the real
window's second recovery scan, tray setup or settings portal. Both readback
comparisons have overlapping ranges.

Release test, same library, spawn through the first validated pixel readback.
The driver matrix uses the harness's 60-frame run; the separate interposer
and profiler runs use three frames. This path has no Wayland compositor feedback. The loader
found `nvidia_icd.json` and `radeon_icd.json` but no usable NVIDIA kernel
device. `VK_LOADER_DEBUG=all` logged four failures to obtain `vkCreateInstance`
through `vk_icdGetInstanceProcAddr` for `libGLX_nvidia.so.0`. `strace -r -f
-e trace=openat,mmap,ioctl,futex` plus an exec trace showed repeated loads
and eight failed `nvidia-modprobe` executions. Only `VK_LAYER_MESA_device_select`
was inserted; Mesa anti-lag and NVIDIA implicit manifests were present.
The window instead used Rune's direct ICD path for the compositor's AMD
device (`0000:c2:00.0`); the native trace opened RADV and never NVIDIA.

| Headless condition, N=10 each | First readback | GPU init |
|---|---:|---:|
| Default | 460.30 (435.45–502.89) | 435.35 (409.70–472.40) |
| Empty caches | 574.35 (537.07–618.41) | 506.30 (470.20–542.80) |
| `VK_DRIVER_FILES` RADV | 38.84 (34.65–44.33) | 15.35 (13.60–19.10) |
| RADV, empty caches | 172.88 (145.19–1256.13) | 109.05 (89.10–114.40) |
| `VK_ICD_FILENAMES` RADV | 36.85 (34.12–47.71) | 14.55 (13.30–24.10) |
| `VK_LOADER_DRIVERS_DISABLE=nvidia*` | 37.35 (32.64–46.68) | 14.80 (11.70–22.80) |
| `VK_LOADER_LAYERS_DISABLE=~implicit~` | 451.37 (407.43–481.49) | 428.50 (387.20–456.40) |
| RADV, implicit layers disabled | 38.24 (33.37–44.68) | 15.80 (13.00–20.80) |

Keep these overrides diagnostic. They can hide working hybrid, NVIDIA or
software adapters and defeat native direct selection. Preserve Rune's fallback
when feedback is absent, the device changes or the user selects a GPU.

Separate N=10 traces per cache/driver condition used `LD_DEBUG=statistics`,
Rune spans and a local interposer around `dlopen`, ICD and Vulkan entry
points. Spawn → pre-initializers 2.35 (1.92–3.43), including exec, mapping
and dynamic linking; static initialization 0.125 (0.105–0.188).
The dynamic loader reported 574,700 cycles (~0.19 ms at 2.994 GHz TSC),
451,800 for relocations and 63,220 loading objects. Those startup counters
exclude later dynamic loading. Vulkan loader open 0.114, extension enumeration
calls 231.8 and 83.2, instance 107.6 (99.2–125.8). Discovery overall 438.4
(412.8–518.9) → 8.27 (7.74–13.11) with RADV alone. Inside discovery, repeated
NVIDIA loads, interface negotiation and create queries totaled median 35.9,
200.7 and 172.6 ms respectively in a separate N=10 probe.

| Remaining headless stage | Warm default ms (N=10) |
|---|---:|
| Physical device enumeration | 4.50 (2.12–14.42) |
| Selection gap → device request | 0.036 (0.029–0.042) |
| Logical device | 1.50 (0.61–9.62) |
| Device → target | 1.07 (0.94–1.56) |
| Font initialization | 0.22 (0.17–0.27) |
| View / layout / paint | 1.04 / 7.97 / 2.00 |
| Text within frame | 7.27 (6.58–11.47) |
| Encode / first queue submit / semaphore wait | 1.48 / 0.33 / 0.38 |

The wait is part of readback, not its entire CPU cost. The 1240×820 RGBA8
target and 2048×256 R8 atlas took 0.002 and 0.004 ms in image creation alone.
Single sample. Actual `vkCreateShaderModule` inputs were two 123,396-byte
SPIR-V modules (magic `0x07230203`), not runtime WGSL source. Warm modules
0.031 / 0.042 ms, fresh 0.033 / 0.044; graphics pipelines 0.075 / 0.125
warm versus 81.48 / 45.54 fresh. Pipeline work can overlap layout.
`$XDG_CACHE_HOME/rune/pipeline-cache/{vk-,vku-}*.bin` supplied 65,144 and
100,592 bytes to pipeline cache creation on every warm run, zero fresh.
Mesa also wrote `mesa_shader_cache` and `radv_builtin_shaders`. These are
cache inputs and timing evidence, not per-shader hit counters.

RADV with Rune cache off/on: 40.33 / 41.87, Mesa cache off: 42.08 (N=10).
Disabling both raised 40.12 → 131.05 (N=5). Keep both caches. Separate N=5
environment probes: default 465.92, `RUNE_GPU_BACKEND=gl` 463.64,
`WGPU_POWER_PREF=high` 463.53, RADV with debug/validation disabled 39.26.
No proof of a backend switch or win. No validation layer was installed in
the active stack. Rune disables indirect-call validation and derives required
limits from default/downlevel limits, adapter alignment, resolution, bindings
and feature requirements. Changing features, formats or sample count would
affect rendering, not remove ICD probing. No such changes shipped.

### CPU profile and executable experiments

Separate release build with debug symbols and frame pointers. `perf stat`
on the headless test: 444.58 ms elapsed, 195.72 ms task clock, 476,819,152
cycles, 800,365,855 instructions, 25,003 minor faults, zero major.
`perf record --all-user --user-callchains --no-buildid -m 64 -g -F 999
-e cycles:u --call-graph dwarf,8192` recorded 701 samples, zero lost.
Top-down `perf report --stdio --children --sort symbol` below. Inclusive
shares overlap; neither these nor the self shares measure blocked wall time.

| Caller / subtree | Inclusive cycle share |
|---|---:|
| Loader `_dl_catch_exception` | 62.49% |
| `dlopen` | 52.72% |
| `eglGetProcAddress` → `pthread_once` | 42.66% |
| `vk_icdNegotiateLoaderICDInterfaceVersion` | 32.12% |
| `vk_icdGetInstanceProcAddr` | 6.63% |

Self by DSO: loader 39.89%, NVIDIA EGL core 16.27%, GL core 12.50%,
GPU compiler 5.91%, EGL 2.18%, libc 9.94%, test executable 4.29%, RADV
1.37%. The loader-heavy profile comes largely from late driver loading.

Default ELF already uses `BIND_NOW` and GNU hash, 77,855 relative relocations,
96-byte init array. Direct dependencies include libstdc++, libm, PipeWire,
Opus, libgcc_s, libc and the ELF loader. Vulkan is loaded dynamically.
Relinking PipeWire or Opus behind another loader is not justified by ~0.02 ms
initial object loading. N=10 interleaved native launches under shared load;
N=5 runs of 300 s local transcription per variant. Every transcript matched
the 44-utterance reference. RTF is wall seconds / audio seconds.

| Variant | Stripped bytes | Native ms | RTF |
|---|---:|---:|---:|
| Default | 73,313,456 | 34.82 (26.33–38.42) | .0337 (.0317–.0367) |
| `-z lazy` | 73,313,360 | 32.57 (25.84–39.94) | .0313 (.0310–.0343) |
| `--icf=safe` | 73,313,456 | 32.66 (26.32–39.34) | .0316 (.0313–.0352) |
| `--hash-style=sysv` | 73,317,552 | 34.30 (27.17–39.76) | .0318 (.0313–.0324) |
| ThinLTO | 72,634,048 | 32.91 (28.06–41.68) | .0316 (.0313–.0352) |
| One codegen unit | 64,156,928 | 32.76 (27.56–61.21) | .0318 (.0312–.0323) |

No clear native improvement; retain the release profile and eager linking.

## What the first frame costs, master against the merged tree

Release builds of `6ca21ca` (master, Rune `f7c0022`) and `463f67f` (merged, Rune `1ad86917`)
in the private Sway above, 600 meetings, Home. Uninstrumented, 12 alternating pairs, load
2.9–4.2: first complete buffer **15.03 (13.52–17.06)** on master, **22.43 (21.65–24.23)**
merged. The same binaries with a probe that prints Rune's marks and the first frame's stage
times (a thread that sleeps 350 ms, then writes them; frame stages through
`App::on_frame_observation_when`), 12 pairs, load 9.5, ms from spawn unless a duration:

| Median (range) | master | merged |
|---|---:|---:|
| `main` entered | 2.06 (1.55–2.85) | 2.09 (1.63–3.11) |
| Event loop built, after `main` | 2.50 | 1.53 |
| Fonts registered (`text.begin` → `text.fonts`), all six | 0.23 | 0.18 |
| **`setup` (`app.setup` → `app.setup.done`)** | **4.49** | **8.71** |
| Window made (`window.create` → `window.created`) | 0.59 | 0.67 |
| **Window made → first layout done** | **6.51** | **8.44** |
| of it, view | 0.65, 2 passes | 0.74, 2 passes |
| of it, layout, text included | 2.19, 2 passes | 3.62, 2 passes |
| of it, text shaping | 1.26, 52 runs, 219 glyphs | 2.99, 42 runs, 255 glyphs |
| of it, paint (the draw list) | 1.92 | 2.02 |
| Masks, then the CPU's paint | 0.29, 0.43 | 0.30, 0.29 |

Durations are differences of medians. Of the 7.4 ms between the two, 4.2 is inside `setup`
and 1.9 in the first frame; the event loop is 1 ms quicker than it was. The frame's 1.9 is
text: fewer runs take 1.7 ms longer to shape.

**Why shaping costs more.** Rune's old pin shaped with HarfRust and Parley. The new one has
its own engine, which builds a table per font instance (`rune-text/src/engine/ascii_table`,
"`rune-font`-verified per-`ShapePlan` ASCII shaping fast path") the fourth time that
instance shapes a run, or the first time it shapes one of 64 bytes or more
(`ASCII_WARMUP_RUNS`, `ASCII_WARMUP_BYTES` in `engine/shaper/mod.rs`). Building it walks the
font's GSUB and GPOS over ASCII. Each weight of Inter is its own instance. On a launch the
tables are built inside the first frame: `perf record -F 25000 -e cpu-clock:u` on the
window's main thread puts 1.47 ms a launch (9 launches) in the table's build on Home, and
about 4.7 ms on a restored meeting page (7 launches), which has more faces. An app has no
switch for it. It is in the Rune issue draft in [results.md](results.md).

**A restored meeting** (newest, two hours, transcript open; master has no restore to compare
with), merged, 10 runs, load 3.9: first buffer 31.18 (30.38–34.09). Window made → layout
14.32: view 0.77, layout 7.83 with 6.92 of shaping in 114 runs, paint 3.65. `setup` is
10.35 there. The transcript is a virtual list and only its rows in sight are built; the
notes are not, and every paragraph is shaped to know its height. How that grows with a long
document wasn't measured: the generated meeting's notes fit on a screen.

**What isn't the cost.** The six font files: 0.18 ms to register all of them; a face costs
when it first shapes, not when it is registered. Layers for menus, confirmations and unsaved
notes: they return nothing while closed, and the whole view is 0.45 ms. The sidebar is a
virtual list. The CPU's painting is 0.6 ms. The new backend makes 12 `wl_registry`
connections and 14 `sync` round-trips before the first buffer against 5 and 8, most of them
the GPU's thread asking for the compositor's device (`zwp_linux_dmabuf_v1.get_default_feedback`
×7) beside the frame, not ahead of it.

### The first frame builds the window once, `3bb1b52`

The view read the root's rect for the window's width, which only a layout can answer, so
Rune ran the first view and layout twice. `Cx::window_width` is known beforehand. With the
probe, 12 pairs, load 2.6: view 0.67 → 0.45 ms and layout 3.52 → 3.28, one pass each, window
made → layout 8.50 → 7.31. First buffer 23.17 (22.32–24.35) → 22.34 (21.01–23.66) with the
probe, and without it 22.43 (21.65–24.23) → 22.18 (20.81–24.57), N=12, load 2.5–6.8: the
ranges overlap, so the window is not shown to be faster, only to do less. The restored
meeting: 31.18 (30.38–34.09) → 30.75 (29.24–34.40). All 342 scene renders are byte for byte
what they were, and the first frame still matches the settled one (`first_frame_tests`).

Against master, same run as the first line above: 15.03 (13.52–17.06) → 22.24
(21.14–24.97). The target is not met by anything in the frame's content.

### Tried and dropped

- **Registering Charter's italics later.** Nothing to win: all six files register in
  0.18 ms, and a face that arrives late would move text.
- **`App::layout_seed`** (the last run's layout reads, kept in a state file): the one read
  the first view made is gone, so there is nothing to seed.
- **Skipping closed layers, sidebar rows below the fold:** already so.
- **Fewer font instances on the first frame** (one weight of Inter where three are used),
  to build fewer shaping tables: it changes what the window looks like.

### The floor on this machine, today's Rune

Adding the stages: `main` 2.1, event loop 1.5, fonts 0.2, window 0.7, the first frame of Home
7.3 after `3bb1b52`, masks and paint 0.6: 12.4 ms with no `setup` at all. Master's `setup`
took 4.5, which would give 16.9; the merged one takes 8.7 and gives 21.1, close to the 22.2
measured. Reaching master's 15.0 needs `setup` at about 2.6 ms, or 4.1 if Rune stops
building shaping tables in the first frame. These are sums of medians from separate stages,
an estimate and not a measurement.

