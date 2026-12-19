"""Linux release measurements. All Runola children start with an allowlist environment."""

import argparse
import concurrent.futures
import contextlib
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import resource
import shutil
import statistics
import subprocess as sp
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "target"
BIN = TARGET / "release"
AUDIO = BIN / "examples/perf_audio"
BENCH = BIN / "examples/bench"


def sandbox(root):
    root = root.resolve()
    env = {"PATH": "/usr/bin:/bin", "RUNOLA_KEYRING": "off", "LANG": "C.UTF-8",
           "DBUS_SESSION_BUS_ADDRESS": "unix:path=/dev/null", "DBUS_SYSTEM_BUS_ADDRESS": "unix:path=/dev/null"}
    for key, directory in dict(HOME="home", XDG_CONFIG_HOME="config", XDG_DATA_HOME="data",
                               XDG_STATE_HOME="state", XDG_CACHE_HOME="cache", XDG_RUNTIME_DIR="run",
                               TMPDIR="tmp", RUNOLA_LIBRARY="library").items():
        (root / directory).mkdir(mode=0o700)
        env[key] = str(root / directory)
    (root / ".runola-perf").touch()
    return dict(cwd=root, env=env)


def load():
    return sp.check_output(["uptime"], text=True).strip()


def capture(tone, seconds=300):
    """A private server, no hardware monitors, and no route to the session's sockets."""
    with tempfile.TemporaryDirectory(dir=TARGET) as tmp, contextlib.ExitStack() as stack:
        root = Path(tmp)
        opts = sandbox(root)
        opts["env"].update(PIPEWIRE_RUNTIME_DIR=str(root / "run"), PIPEWIRE_REMOTE="pipewire-0")

        def start(*args):
            p = stack.enter_context(sp.Popen(args, **opts, stdout=sp.DEVNULL, stderr=sp.DEVNULL))
            stack.callback(p.terminate)
            return p

        server = start("pipewire")
        for _ in range(100):
            if (root / "run/pipewire-0").is_socket():
                break
            time.sleep(.02)
        else:
            raise RuntimeError("private PipeWire server failed")
        # The policy profile links clients, unlike main it has no hardware discovery.
        policy = start("wireplumber", "-p", "policy")
        for name, media in (("test-sink", "Audio/Sink"), ("test-mic", "Audio/Source/Virtual")):
            properties = ("{ factory.name=support.null-audio-sink object.linger=true "
                          f"node.name={name} media.class={media} audio.position=[ FL FR ] }}")
            sp.run(["pw-cli", "create-node", "adapter", properties], **opts, check=True, stdout=sp.DEVNULL)
        time.sleep(.6)
        nodes = json.loads(sp.check_output(["pw-dump"], **opts))
        audio = {n["info"]["props"].get("node.name") for n in nodes
                 if n["type"].endswith(":Node") and n["info"]["props"].get("media.class", "").startswith("Audio/")}
        if audio != {"test-mic", "test-sink"} or policy.poll() is not None or server.poll() is not None:
            raise RuntimeError(f"private graph failed: {audio}")
        player = start("pw-play", "--target", "test-sink", tone)
        time.sleep(.3)
        before = load()
        recorder = stack.enter_context(sp.Popen([AUDIO, "capture", str(seconds)], **opts, stdout=sp.PIPE))
        stack.callback(recorder.terminate)
        proc = Path(f"/proc/{recorder.pid}")
        samples = []
        while recorder.poll() is None:
            try:
                stat = (proc / "stat").read_text().split()
                rss = int((proc / "statm").read_text().split()[1])
            except FileNotFoundError:
                break
            if rss:
                samples.append((time.monotonic(), sum(map(int, stat[13:15])), rss))
            time.sleep(1)
        if recorder.wait() or player.poll() is not None or len(samples) < seconds - 1:
            raise RuntimeError("capture did not complete")
        rows = json.load(recorder.stdout)
        t, ticks, _ = samples[1]
        rows["capture CPU %"] = 100 * (samples[-1][1] - ticks) / os.sysconf("SC_CLK_TCK") / (samples[-1][0] - t)
        rows["capture RSS MiB"] = statistics.median(s[2] for s in samples[1:]) * os.sysconf("SC_PAGE_SIZE") / 2**20
        return before, rows


def captures(opts, runs, seconds=300):
    tone = opts["cwd"] / "tone.wav"
    sp.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"sine=frequency=440:duration={seconds+10}",
            "-ac", "2", "-ar", "48000", tone], check=True, **opts)
    with concurrent.futures.ThreadPoolExecutor(max_workers=5) as pool:
        return list(pool.map(lambda _: capture(tone, seconds), range(runs)))


def build():
    env = dict(os.environ, CARGO_TARGET_DIR=str(TARGET), CARGO_PROFILE_DEV_DEBUG="0")
    def cargo(*args):
        return sp.check_output(["cargo", *args, "--locked", "--release"], cwd=ROOT, env=env, text=True)
    cargo("build", "-p", "runola", "-p", "runola-cli", "--bins")
    cargo("build", "-p", "runola-cli", "--example", "bench", "--example", "perf_audio")
    output = cargo("test", "-p", "runola", "--features", "rune/tooling", "--no-run", "--message-format=json-render-diagnostics")
    return next(line["executable"] for line in map(json.loads, output.splitlines()) if line.get("executable"))


def test(binary, case):
    return [binary, "--ignored", "--nocapture", "--test-threads=1", "--exact", "app::tests::perf::" + case]


def scene(case):
    events = []
    fps, frames, warm = 60, 150, 30
    if case == "start":
        frames = 60
    elif case == "recording":
        fps, frames, warm = 10, 601, 1
    elif case == "cycles":
        frames = 460
    elif case == "memory":
        frames = 130
    elif case.endswith("wheel"):
        warm, frames = 15, 145
        x = 120 if case == "sidebar wheel" else 1040
        events = [dict(t=(i+warm)/fps, type="wheel", x=x, y=405, dy=-40) for i in range(120)]
    elif case in ("filter", "palette"):
        fps, frames, warm = 100, 126, 25
        events.append(dict(t=.1, key="filter") if case == "filter" else dict(t=.1, type="key", name="k", cmd=True))
        events.extend(dict(t=.25+i*.08, type="type", text=c) for i, c in enumerate("pilot"))
    return events, fps, frames, warm


def distribution(case, frames):
    rows = {case + " frames": len(frames)}
    totals = [f[0]+f[1] for f in frames]
    for name, samples in zip(("total", "update", "encode", "view", "layout", "paint", "text", "poll"),
                             [totals, *zip(*frames)], strict=True):
        ordered = sorted(samples)
        for p in (50, 95, 99):
            rows[f"{case} {name} p{p} ms"] = ordered[(p*len(samples)-1)//100]
    rows[case + " worst ms"] = max(totals)
    rows[case + " worst poll ms"] = max(f[-1] for f in frames)
    for limit in (8.3, 16.7):
        rows[f"{case} over {limit} ms"] = sum(t > limit for t in totals)
    return rows


def window(opts, binary, case, count=600, *, burst=False):
    root = opts["cwd"]
    events, fps, frames, warm = scene(case)
    (root / "events.json").write_text(json.dumps(events))
    args = ["--frames", str(frames), "--fps", str(fps), "--scale", "1", "--theme", "light", "--script", "events.json"]
    if case in ("start", "filter", "palette", "recording") and not burst:
        args.append("--realtime")
    env = dict(opts["env"], RUNOLA_PERF=case, RUNOLA_PERF_ARGS=json.dumps(args), RUNOLA_LIBRARY=str(root / str(count)))
    name = f"{case} {count}" if case == "start" else case
    if burst:
        name += " burst"
    samples, rows, checks = [], {}, []
    start = time.monotonic_ns()
    with (root / "rune.log").open("w") as log, sp.Popen(
        test(binary, "window"), cwd=root, env=env, text=True, stdout=sp.PIPE, stderr=log
    ) as p:
        for line in p.stdout:
            if line.startswith("frame "):
                if case == "start" and not samples:
                    # Rune settles after finish_blocking; the pixels callback runs a tick later.
                    rows[f"{name} pixels ms"] = (time.monotonic_ns()-start)/1e6
                samples.append(list(map(float, line.split()[1:])))
            elif line.startswith("memory "):
                _, label, data = line.split(maxsplit=2)
                for field, kib in json.loads(data).items():
                    rows[f"{name} {label} {field.removesuffix(' KiB')} MiB"] = kib / 1024
            elif "open " in line:
                actual, ms = line.split("open ")[-1].split()
                assert int(actual) == count
                if case == "start":
                    rows[name + " open ms"] = float(ms)
            else:
                checks.append(line.strip())
        if p.wait() or len(samples) != frames:
            reason = (root / "rune.log").read_text()
            raise RuntimeError(f"{name}: expected {frames} frames, saw {len(samples)}: {checks[-8:]}\n{reason}")
    if case == "start":
        assert "pixels" in checks and name + " idle RSS MiB" in rows
        gpu = re.search(r"gpu init ([\d.]+) ms", (root / "rune.log").read_text())
        if gpu:
            rows[name + " GPU init ms"] = float(gpu[1])
        rows[name + " frame ms"] = sum(samples[0][:2])
        rows[name + " first layout ms"] = samples[0][3]
    elif case in ("cycles", "memory"):
        if case == "memory":
            rows.update(distribution("open meeting", samples[30:50]))
        last = "closed20" if case == "cycles" else "searched20"
        for field in ("RSS", "PSS", "malloc"):
            if f"{case} before {field} MiB" in rows:
                rows[f"{case} growth {field} MiB"] = rows[f"{case} {last} {field} MiB"] - rows[f"{case} before {field} MiB"]
    else:
        if case.endswith("wheel"):
            assert "scrolled" in checks
        if case in ("filter", "palette"):
            assert "searched" in checks
        if case == "recording":
            assert "recorded" in checks
        if case == "home":
            assert all(max(col) > 0 for col in zip(*samples))
        rows.update(distribution(name, samples[warm:warm+120] if case.endswith("wheel") else samples[warm:]))
    return rows


def measured(opts, cmd, name, session=None):
    with sp.Popen([BENCH, "--measure", *cmd], **opts, text=True, stdin=sp.PIPE, stdout=sp.PIPE) as p:
        if session:
            session(p)
        p.stdin.close()
        output = p.stdout.read()
        if p.wait():
            raise RuntimeError(f"{name} failed: {output[-500:]}")
    usage = json.loads((opts["cwd"] / "usage.json").read_text())
    return output, {name + " " + key: value for key, value in usage.items()}


def attribution(opts, binary):
    env = dict(opts["env"], RUNOLA_PERF="items")
    out = sp.check_output(test(binary, "attribution"), cwd=opts["cwd"], env=env, text=True)
    return json.loads(re.search(r"perf (\{.*\})", out)[1])


def search_cost(opts, binary):
    root = opts["cwd"]
    env = dict(opts["env"], RUNOLA_LIBRARY=str(root / "bench600"))
    start = time.monotonic()
    before = resource.getrusage(resource.RUSAGE_CHILDREN)
    with sp.Popen([binary, "--ignored", "--nocapture", "first_search"], cwd=root, env=env,
                  stdout=sp.PIPE, text=True) as proc:
        out = proc.stdout.read()
        # Linux keeps the child's logical read counter until waitpid reaps it.
        os.waitid(os.P_PID, proc.pid, os.WEXITED | os.WNOWAIT)
        io = Path(f"/proc/{proc.pid}/io").read_text()
        assert proc.wait() == 0 and "1 passed" in out, out
    after = resource.getrusage(resource.RUSAGE_CHILDREN)
    return {
        "search wall s": time.monotonic() - start,
        "search CPU s": (after.ru_utime - before.ru_utime) + (after.ru_stime - before.ru_stime),
        "search logical MB": int(re.search(r"rchar: (\d+)", io)[1]) / 1e6,
        "search worst typing ms": max(map(float, re.findall(r"worst +([\d.]+) ms per keystroke", out))),
    }


def details(opts, binary):
    root = opts["cwd"]
    rows = search_cost(opts, binary)
    for case in ("retained", "latency", "sequence"):
        env = dict(opts["env"], RUNOLA_PERF=case)
        out = sp.check_output(test(binary, case), cwd=root, env=env, text=True)
        data = json.loads(re.search(r"perf (\{.*\})", out)[1])
        if case == "sequence":
            hits = "\n".join(line for line in out.splitlines() if line.startswith("results "))
            assert hits and len(hits.splitlines()) == len(data)
            print("Ordered hits SHA256:", hashlib.sha256(hits.encode()).hexdigest(), file=sys.stderr)
            data = {f"{key} logical MB": value for key, value in data.items()}
        rows.update({f"{case} {key}": value for key, value in data.items()})
        for stage, fields in re.findall(r"memory (\w+) (\{.*\})", out):
            for key, kib in json.loads(fields).items():
                rows[f"{case} {stage} {key.removesuffix(' KiB')} MiB"] = kib / 1024
    for case in ("home", "history", "commands", "menu"):
        rows.update(window(opts, binary, case))
        # Interposition perturbs timing. Count allocations in a separate, otherwise identical replay.
        env = dict(opts["env"], LD_PRELOAD=str(root / "calls.so"))
        window(dict(opts, env=env), binary, case)
        calls = re.findall(r"allocs: ([a-f0-9]+) ([a-f0-9]+)", (root / "rune.log").read_text())
        _, _, frames, warm = scene(case)
        assert len(calls) == frames
        for i, key in enumerate(("allocation calls", "requested bytes")):
            rows[f"{case} {key}"] = statistics.median(int(c[i], 16) for c in calls[warm:])
    return rows


def launch(opts, binary, iteration, xvfb):
    root = opts["cwd"]
    rows = {}
    # "CPU painter" is the frame a Linux window shows first, before any GPU exists; the others
    # wait for the GPU, as only the headless harness does.
    configs = [("fonts", {}), ("no fonts", {"PERF_NO_FONTS": "1"}),
               ("cache on", {"RUNE_PIPELINE_CACHE": "on"}), ("cache off", {"RUNE_PIPELINE_CACHE": "off"}),
               ("CPU painter", {"RUNE_CPU_FIRST": "only"})]
    for label, settings in configs[::(-1)**iteration]:
        trial = window(dict(opts, env=dict(opts["env"], **settings)), binary, "start")
        marks = json.loads(re.search(r"launch (\{.*\})", (root / "rune.log").read_text())[1])
        rows.update({f"{label} {k}": v for k, v in (trial | marks).items()})
    if xvfb:
        with sp.Popen([xvfb, "-displayfd", "1", "-nolisten", "tcp", "-noreset", "-screen", "0", "1440x960x24"],
                      **opts, stdout=sp.PIPE, text=True) as server:
            try:
                number = server.stdout.readline().strip()
                assert number.isdigit() and server.poll() is None
                for mode in ["auto", "only"][::(-1)**iteration]:
                    env = dict(opts["env"], DISPLAY=":" + number, RUNOLA_PERF_XVFB=":" + number,
                               RUNOLA_PERF="native", RUNE_CPU_FIRST=mode)
                    out = sp.check_output(test(binary, "native"), cwd=root, env=env, timeout=15, text=True)
                    marks = json.loads(re.search(r"perf (\{.*\})", out)[1])
                    rows[f"X11 {mode} first CPU frame ms"] = marks["frame.first.cpu"]
                    rows[f"X11 {mode} window create ms"] = marks["window.create"]
                    # Absent where the GPU can't take the window over (Xvfb has no DRI3).
                    if "gpu.window.handed" in marks:
                        rows[f"X11 {mode} GPU takes over ms"] = marks["gpu.window.handed"]
            finally:
                server.terminate()
    return rows


def mcp(p):
    def ask(method, params):
        request = dict(jsonrpc="2.0", id=1, method=method, params=params)
        print(json.dumps(request), file=p.stdin, flush=True)
        reply = json.loads(p.stdout.readline())
        if "result" not in reply or reply["result"].get("isError"):
            raise RuntimeError(reply)
        return reply["result"]

    def call(name, **args):
        return ask("tools/call", dict(name=name, arguments=args))

    ask("initialize", dict(protocolVersion="2025-06-18", capabilities={}, clientInfo=dict(name="perf", version="1")))
    assert len(call("list_meetings")["structuredContent"]["meetings"]) == 20
    assert call("search_meetings", query="pricing")["structuredContent"]["hits"]
    lines = 0
    while True:
        page = call("read_transcript", meeting="last", cursor=str(lines))["content"][0]["text"]
        count = int(re.search(r"(\d+) of 1200 lines", page)[1])
        assert count > 0 and page.count("\n[") >= count
        lines += count
        cursor = re.search(r'cursor="(\d+)"', page)
        if not cursor:
            break
        assert int(cursor[1]) == lines
    assert lines == 1200


def backend(opts):
    root = opts["cwd"]
    sp.run([BENCH, "--json", "bench.json"], **opts, stdout=sp.DEVNULL, check=True)
    data = json.loads((root / "bench.json").read_text())
    assert data["meetings"] == data["lines"] == 600
    rows = {f"{r['group']} {r['name']} ms": r["ms"] for r in data["rows"]}
    for command in ("runola todo", "runola --version", "runola-cli --version", "runola list --limit 1000",
                    "runola search pricing", "runola search zebra", "runola show last", "runola status"):
        exe, *args = command.split()
        out, usage = measured(opts, [BIN / exe, *args], command)
        assert out.strip() or "zebra" in command
        if "list" in command:
            assert "Pricing call 301" in out and "Retro 599" in out
        if "show" in command:
            assert "Retro 599" in out
        rows[command + " peak MiB"] = usage[command + " peak MiB"]
    _, usage = measured(opts, [BIN / "runola", "mcp"], "MCP 1200 lines", mcp)
    rows.update(usage)
    return rows


def generate_audio(opts):
    root = opts["cwd"]
    # Re-mux the packet stream rather than paying to make an hour of AAC on every run.
    def ff(*args):
        sp.run(["ffmpeg", "-v", "error", *args], **opts, check=True)
    ff("-f", "lavfi", "-i", "sine=frequency=440:duration=30", "-ar", "44100", "-ac", "2",
       "-c:a", "aac", "-b:a", "96k", "tone.aac")
    # Loop raw packets, not M4A edit lists: repeating encoder delay loses ~3 s per hour.
    tone = (root / "tone.aac").read_bytes()
    with (root / "hour.aac").open("wb") as f:
        for _ in range(121):
            f.write(tone)
    ff("-i", "hour.aac", "-t", "3600", "-c", "copy", "hour.m4a")
    models = Path(os.getenv("XDG_DATA_HOME") or Path.home()/".local/share") / "runola/models"
    cargo = Path(os.getenv("CARGO_HOME") or Path.home()/".cargo")
    clip = next(cargo.glob("git/checkouts/transcribe.cpp-*/5c01a04/samples/multitalker-2spk-mix.wav"), None)
    files = ["parakeet-tdt-0.6b-v3-Q8_0.gguf", "diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf"]
    if not clip or not all((models / f).is_file() for f in files):
        return False
    for f in files:
        shutil.copyfile(models / f, root / f)
    ff("-stream_loop", "-1", "-i", clip, "-t", "300", "-ar", "48000", "-ac", "1",
       "-c:a", "libopus", "-b:a", "32k", "speech.ogg")
    return True


def pipeline(opts, binary, speech):
    rows = {}
    commands = [("import", [AUDIO, "import"]), ("write-up", test(binary, "write_up"))]
    if speech:
        commands.append(("speech", [AUDIO, "speech"]))
    for name, cmd in commands:
        output, usage = measured(opts, cmd, name)
        if name == "speech" and "RUNOLA_PERF_COMPARE" in opts["env"]:
            words = (opts["cwd"] / "utterances.json").read_bytes()
            print("Timed utterances SHA256:", hashlib.sha256(words).hexdigest(), file=sys.stderr)
        if name == "import" and output.startswith("stages "):
            times = output.splitlines()[0].split()[1:]
            labels = ("decode CPU s", "resample CPU s", "peak and encode CPU s", "sync wall s")
            rows.update(zip(labels, map(float, times), strict=True))
        rows.update(usage)
        rows.update(json.loads(re.search(r"(\{.*\})", output)[1]))
    shutil.rmtree(opts["cwd"] / "import")
    return rows


def summary(values):
    return {"n": len(values), "median": statistics.median(values), "min": min(values), "max": max(values)}


def show(a, b=None, *, comparable=True):
    def spread(s):
        if not s:
            return "–"
        def fmt(v):
            return str(v) if isinstance(v, int) else f"{v:.5g}"
        return f"{fmt(s['median'])} ({fmt(s['min'])}–{fmt(s['max'])})"
    print("| measurement | N | median (min–max) |" + (" N | after | delta |" if b else ""))
    print("|---|---:|---:|" + ("---:|---:|---:|" if b else ""))
    # Preserve the raw keys so older GPU-waiting baselines still match.
    labels = {
        "warm cache first commit ms": "launch: Wayland first complete frame ms",
        "warm cache dma-buf commit ms": "Wayland GPU takes over ms",
        "cold cache first commit ms": "Wayland cold cache first complete frame ms",
        "cold cache dma-buf commit ms": "Wayland cold cache GPU takes over ms",
        "CPU painter start 600 pixels ms": "launch: CPU painter first complete frame ms (headless)",
    }
    keys = dict.fromkeys([*a, *(b or {})])
    for key in sorted(keys, key=lambda k: not labels.get(k, "").startswith("launch:")):
        x = a.get(key, {})
        label = labels.get(key, key)
        if key not in labels and re.search(r"\bstart \d+ pixels ms$", key):
            label = "headless, waits for GPU: " + key
        line = f"| {label} | {x.get('n', 0)} | {spread(x)} |"
        if b:
            y = b.get(key, {})
            verdict = "not measured"
            if x and y:
                delta = y["median"] - x["median"]
                verdict = f"{delta:+.4g}"
                if x["median"]:
                    verdict += f" ({delta/abs(x['median']):+.1%})"
                noise = max(s["max"] - s["min"] for s in (x, y))
                if not comparable:
                    verdict += " different machines"
                elif not key.endswith(" bytes"):
                    if min(x["n"], y["n"]) < 2:
                        verdict += " unreplicated"
                    elif abs(delta) <= noise or x["min"] <= y["max"] and y["min"] <= x["max"]:
                        verdict += " within noise"
            line += f" {y.get('n', 0)} | {spread(y)} | {verdict} |"
        print(line)


def size(opts):
    root = opts["cwd"]
    rows = {}
    for name in ("runola", "runola-cli"):
        sp.run(["strip", "-o", root/name, BIN/name], check=True, **opts)
        rows[name + " packaged bytes"] = (BIN/name).stat().st_size
        rows[name + " stripped bytes"] = (root/name).stat().st_size
    return rows


GROUPS = ("size", "window", "recording", "backend", "pipeline", "capture", "attribution")


def run(opts, binary, groups, n, report):
    root = opts["cwd"]
    if "details" in groups:
        sp.run(["cc", "-O2", "-shared", "-fPIC", "-o", root / "calls.so", ROOT / "scripts/perf-calls.c"],
               **opts, check=True)
        sp.run([BENCH, "--make", "bench600"], **opts, check=True)
    if set(groups).intersection(("window", "recording", "backend", "attribution", "details", "launch")):
        opts["env"]["RUNOLA_LIBRARY"] = str(root / "600")
        (root / "config/runola").mkdir()
        (root / "config/runola/config.toml").write_text('[assistants]\nenabled = true\naccess = ["read"]\n')
        sp.run([BENCH, "--make", "600", "--long-last"], **opts, check=True)
    if "launch" in groups:
        xvfb = shutil.which("Xvfb")
        if not xvfb:
            report["skips"].append("native CPU launch: missing Xvfb")
        window(opts, binary, "start")
    if "window" in groups:
        for count in (0, 3000):
            sp.run([BENCH, "--make", str(count), "--meetings", str(count)], **opts, check=True)
        # Pay shader compilation and the first font cache fill before timing a cold process.
        window(opts, binary, "start", 0)
    if "pipeline" in groups:
        if os.getenv("RUNOLA_PERF_COMPARE") == "1":
            opts["env"]["RUNOLA_PERF_COMPARE"] = "1"
        speech = generate_audio(opts)
        if not speech:
            report["skips"].append("speech: missing models or transcribe.cpp sample")
    if "size" in groups:
        report["runs"].append(dict(case="size", load=load(), rows=size(opts)))
    for i in range(n):
        def measure(case, fn, *args, **kwargs):
            before = load()
            print(f"{case} {i+1}/{n}: {before}", file=sys.stderr, flush=True)
            rows = fn(opts, *args, **kwargs)
            report["runs"].append(dict(case=case, load=before, rows=rows))
        if "window" in groups:
            for count in (0, 600, 3000):
                measure(f"start {count}", window, binary, "start", count)
            for case in ("home", "meeting", "transcript wheel", "sidebar wheel", "filter", "palette",
                         "playback", "settings", "people", "items", "memory", "cycles"):
                measure(case, window, binary, case)
        if "recording" in groups:
            measure("recording", window, binary, "recording")
        if "details" in groups:
            measure("details", details, binary)
        if "launch" in groups:
            measure("launch", launch, binary, i, xvfb)
        if "backend" in groups:
            measure("backend", backend)
        if "attribution" in groups:
            measure("attribution", attribution, binary)
            measure("recording burst", window, binary, "recording", burst=True)
        if "pipeline" in groups:
            measure("pipeline", pipeline, binary, speech)
    if "capture" in groups:
        tools = ("pipewire", "wireplumber", "pw-play", "pw-cli", "pw-dump")
        if all(shutil.which(tool) for tool in tools):
            print("capture: five minutes on private PipeWire graphs", file=sys.stderr, flush=True)
            for before, rows in captures(opts, n):
                report["runs"].append(dict(case="capture", load=before, rows=rows))
        else:
            report["skips"].append("capture: missing PipeWire tools")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compare", nargs=2, type=Path, metavar=("BEFORE", "AFTER"))
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--only", nargs="+", choices=(*GROUPS, "details", "launch"), default=GROUPS)
    parser.add_argument("--out", type=Path, default=TARGET / "perf.json")
    args = parser.parse_args()
    if args.compare:
        a, b = (json.loads(path.read_text()) for path in args.compare)
        if a["machine"] != b["machine"]:
            print("Different machines: deltas are inconclusive", file=sys.stderr)
        show(a["summary"], b["summary"], comparable=a["machine"] == b["machine"])
        return
    if args.runs < 1 or sys.platform != "linux" or not __debug__:
        parser.error("needs Linux, Python assertions enabled, and at least one run")
    started = time.monotonic()
    binary = build()
    def command(*cmd):
        return sp.check_output(cmd, cwd=ROOT, text=True).strip()
    machine = dict(host=platform.node(), os=command("uname", "-srm"), cpus=len(os.sched_getaffinity(0)),
                   cpu=re.search(r"model name\s+: (.*)", Path("/proc/cpuinfo").read_text())[1],
                   fs=command("findmnt", "-no", "FSTYPE", "-T", str(TARGET)))
    report = dict(date=time.strftime("%Y-%m-%d"), sha=command("git", "rev-parse", "HEAD"),
                  dirty=command("git", "status", "--porcelain"),
                  machine=machine, command=sys.argv[1:], rust=command("rustc", "-V"), runs=[], skips=[], errors=0)
    with tempfile.TemporaryDirectory(dir=TARGET) as tmp:
        run(sandbox(Path(tmp)), binary, args.only, args.runs, report)
    if "size" in args.only and shutil.which("cargo-bloat"):
        report["bloat"] = command("cargo", "bloat", "--release", "-p", "runola", "--crates", "-n", "15")
    values = {}
    for trial in report["runs"]:
        for metric, value in trial["rows"].items():
            values.setdefault(metric, []).append(value)
    report["summary"] = {k: summary(v) for k, v in values.items()}
    report["seconds"] = round(time.monotonic()-started, 2)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2) + "\n")
    print(f"{args.out}: {report['seconds']} s, {len(report['runs'])} trials, 0 errors")
    for skip in report["skips"]:
        print("Skipped:", skip)
    show(report["summary"])


if __name__ == "__main__":
    main()
