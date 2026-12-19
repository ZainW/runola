"""Compare two release windows on a private headless Sway output. See docs/benchmarks/launch.md."""

import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import runpy
import socket
import subprocess as sp
import tempfile
import time

perf = runpy.run_path(str(Path(__file__).with_name("perf.py")))


@contextlib.contextmanager
def compositor(opts, tools):
    root = opts["cwd"]
    run = Path(opts["env"]["XDG_RUNTIME_DIR"])
    config = root / "sway.conf"
    config.write_text("output * mode 1240x820@60Hz\nxwayland disable\ndefault_border none\n")
    env = dict(opts["env"], WLR_BACKENDS="headless", WLR_HEADLESS_OUTPUTS="1", WLR_LIBINPUT_NO_DEVICES="1",
               WLR_RENDERER="gles2", WAYLAND_DEBUG="server", TZ="UTC")
    if tools:
        env.update(PATH=f"{tools}/bin:/usr/bin", LD_LIBRARY_PATH=str(tools / "lib"))
    with (root / "sway.log").open("w") as log, sp.Popen(
        ["sway", "-c", config], cwd=root, env=env, stdout=log, stderr=log
    ) as server:
        try:
            for _ in range(300):
                sockets = [s for s in run.glob("wayland-*") if s.is_socket()]
                if server.poll() is not None:
                    raise RuntimeError((root / "sway.log").read_text()[-2000:])
                if len(sockets) == 1:
                    break
                time.sleep(.01)
            else:
                raise RuntimeError("Private Sway sockets did not appear")
            yield sockets[0].name
        finally:
            server.terminate()
            server.wait(timeout=5)


def timings(log, started):
    surface = pending = callback = None
    buffers, rows = {}, {}
    for line in log.splitlines():
        stamp = re.match(r"^\[(\d\d):(\d\d):(\d\d\.\d+)]", line)
        if not stamp:
            continue
        seconds = int(stamp[1]) * 3600 + int(stamp[2]) * 60 + float(stamp[3])
        ms = round(((seconds - started) % 86400) * 1000, 3)
        if match := re.search(r"get_xdg_surface\(new id xdg_surface#\d+, (wl_surface#\d+)\)", line):
            if surface is None:
                surface = match[1]
        if match := re.search(r"\.(create_buffer|create_immed)\(new id (wl_buffer#\d+),", line):
            buffers[match[2]] = "shm" if match[1] == "create_buffer" else "dma-buf"
        if surface and surface + "." in line:
            event = line.split(surface + ".", 1)[1]
            if event.startswith("frame(") and not callback:
                callback = re.search(r"wl_callback#\d+", event)[0]
            if event.startswith("attach("):
                pending = re.search(r"wl_buffer#\d+", event)
            if event == "commit()" and pending:
                rows.setdefault("first commit ms", ms)
                rows.setdefault(buffers[pending[0]] + " commit ms", ms)
                pending = None
        if callback and callback + ".done(" in line and "first commit ms" in rows:
            rows.setdefault("frame callback ms", ms)
    if not 0 < rows.get("first commit ms", 0) < 3000:
        raise RuntimeError("No timed buffered xdg_surface commit. Check the Wayland debug log format.")
    return rows


def launch(opts, display, binary, cold, *, check_detection=False):
    root = opts["cwd"]
    (root / "state/runola/window.json").unlink(missing_ok=True)
    env = dict(opts["env"], WAYLAND_DISPLAY=display)
    if cold:
        env["XDG_CACHE_HOME"] = tempfile.mkdtemp(dir=root)
    with (root / "sway.log").open() as log, contextlib.ExitStack() as stack:
        if check_detection:
            path = root / "run/pipewire-0"
            listener = stack.enter_context(socket.socket(socket.AF_UNIX))
            listener.bind(str(path))
            stack.callback(path.unlink)
            listener.listen()
            listener.settimeout(3)
        log.seek(0, 2)
        started = time.time() % 86400
        with sp.Popen([binary], cwd=root, env=env) as app:
            try:
                if check_detection:
                    # A silent audio server must see a connection, but only after a real buffer.
                    stack.enter_context(listener.accept()[0])
                    pos = log.tell()
                    timings(log.read(), started)
                    log.seek(pos)
                # Allow GPU handover before closing. The server timestamps the requests.
                time.sleep(1)
                if app.poll() is not None:
                    raise RuntimeError(f"{binary} exited before close")
                text = log.read()
                if ".create_immed(" not in text:
                    time.sleep(2)
                    text += log.read()
                rows = timings(text, started)
                # Address this instance, independent of compositor focus.
                sp.run([binary, "--quit"], cwd=root, env=env, check=True, timeout=5)
                if app.wait(timeout=5):
                    raise RuntimeError(f"{binary} failed on close")
            finally:
                if app.poll() is None:
                    app.kill()
        return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--tools", type=Path, help="Optional private prefix containing bin/sway and lib")
    parser.add_argument("--runs", type=int, default=10)
    parser.add_argument("--check-detection", action="store_true",
                        help="Require the after binary to connect to PipeWire after the first frame")
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    machine = dict(host=platform.node(), os=platform.release(), cpus=len(os.sched_getaffinity(0)))
    reports = {}
    for name, path in [("before", args.before), ("after", args.after)]:
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        reports[name] = dict(machine=machine, binary=path.name, sha256=digest, runs=[], errors=0)
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        opts = perf["sandbox"](root)
        opts["env"].update(RUNOLA_LIBRARY=str(root / "600"), RUNOLA_MODELS="/dev/null/models",
                           PIPEWIRE_RUNTIME_DIR=str(root / "run"),
                           PIPEWIRE_REMOTE=str(root / "run/pipewire-0"))
        (root / "config/runola").mkdir()
        (root / "config/runola/config.toml").write_text("onboarded = true\n[updates]\nautomatic = false\n")
        (root / "state/runola").mkdir()
        release = (perf["ROOT"] / "crates/runola/src/ui/whats_new.rs").read_text()
        (root / "state/runola/whats-new-seen").write_text(re.search(r'const RELEASE: &str = "([^"]+)"', release)[1])
        sp.run([perf["BENCH"], "--make", "600", "--long-last"], **opts, check=True)
        with compositor(opts, args.tools and args.tools.resolve()) as display:
            if args.check_detection:
                launch(opts, display, args.after.resolve(), False, check_detection=True)
            for i in range(args.runs + 1):
                for cold in ([False, True] if i else [False]):
                    for name in list(reports)[::(-1)**i]:
                        load = perf["load"]()
                        rows = launch(opts, display, getattr(args, name).resolve(), cold)
                        if i:
                            case = "cold cache" if cold else "warm cache"
                            reports[name]["runs"].append(dict(load=load, case=case, rows=rows))
    args.out.mkdir(parents=True, exist_ok=True)
    for name, report in reports.items():
        values = {}
        for trial in report["runs"]:
            for key, value in trial["rows"].items():
                values.setdefault(trial["case"] + " " + key, []).append(value)
        report["summary"] = {key: perf["summary"](v) for key, v in values.items()}
        (args.out / f"{name}.json").write_text(json.dumps(report, indent=2) + "\n")


if __name__ == "__main__":
    main()
