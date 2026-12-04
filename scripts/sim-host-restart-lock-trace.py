#!/usr/bin/env python3
"""Reads the traced runs that sim-host-restart-lock-repro.sh kept and prints
one line a run: what the killed runner's last spawn was doing when the wait
for the kill returned, and when the second runner got or lost the lock.

usage: sim-host-restart-lock-trace.py OUT_DIR
"""

import pathlib
import re
import sys

LINE = re.compile(r"^(\d{10,}) (.*)$")


def events(path):
    found = []
    for name in (f"{path}.out", f"{path}.err"):
        for line in pathlib.Path(name).read_text(errors="replace").splitlines():
            match = LINE.match(line)
            if match:
                found.append((int(match.group(1)), match.group(2)))
    return sorted(found)


def describe(run, trace):
    kills = [(at, text) for at, text in trace if "the wait for the killed runner" in text]
    if not kills:
        return f"{run}\tno kill line"
    killed, text = kills[0]
    first = re.search(r"killed runner (\d+)", text).group(1)
    own = f"pid={first} "
    spawned = set()
    started = {}
    for at, text in trace:
        match = re.search(r"child=(\d+)$", text)
        if match:
            spawned.add(match.group(1))
        if not text.startswith(own):
            continue
        match = re.match(rf"{own}spawning (\w+) \[([^\]]*)\] ?(ThreadId\(\d+\))?", text)
        if match:
            started[match.group(3) or "main"] = (at, match.group(2))
        match = re.match(rf"{own}spawned (\w+) \[([^\]]*)\] ?(ThreadId\(\d+\))?", text)
        if match:
            started.pop(match.group(3) or "main", None)
    hooks = {}
    for at, text in trace:
        match = re.match(r"pid=(\d+) (hook-[a-z-]+) ppid=(\d+)", text)
        if match and match.group(1) not in spawned and match.group(3) in (first, "1"):
            hooks.setdefault(match.group(1), []).append((at, match.group(2), match.group(3)))
    flight = []
    for at, name in started.values():
        flight.append(f"[{name}] started {(at - killed) / 1e6:+.3f} ms")
    for pid, steps in hooks.items():
        for at, step, parent in steps:
            flight.append(f"child {pid} {step} ppid={parent} {(at - killed) / 1e6:+.3f} ms")
    taken = [at for at, text in trace if text.endswith("lock taken") and at > killed]
    refused = [at for at, text in trace if " refused lock=" in text]
    free = [text for _, text in trace if " free last_refusal_ns=" in text]
    if refused:
        outcome = f"refused {(refused[0] - killed) / 1e6:+.3f} ms"
        if free:
            last, grant = re.search(r"last_refusal_ns=(\d+) first_grant_ns=(\d+)", free[0]).groups()
            outcome += (
                f", free between {(int(last) - killed) / 1e6:+.3f}"
                f" and {(int(grant) - killed) / 1e6:+.3f} ms"
            )
    elif taken:
        outcome = f"lock taken {(taken[0] - killed) / 1e6:+.3f} ms"
    else:
        outcome = "no lock line"
    return f"{run}\t{outcome}\t{'; '.join(flight) or 'no spawn in flight'}"


def main():
    out = pathlib.Path(sys.argv[1])
    runs = sorted(
        (int(path.stem.split("-")[1]) for path in out.glob("run-*.out")),
    )
    for run in runs:
        print(describe(run, events(out / f"run-{run}")))


if __name__ == "__main__":
    main()
