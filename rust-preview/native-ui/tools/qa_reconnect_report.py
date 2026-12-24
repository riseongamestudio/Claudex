"""Read an existing Windows quit + Android peer log trial without changing either device."""

import argparse
import datetime as dt
import hashlib
import json
import re
from pathlib import Path


def read(path):
    return json.loads(path.read_text(encoding="utf-8-sig"))


def elapsed_bounds(directory):
    # Android reports its time between each ADB request and response. Use the
    # intersection instead of assuming that either one-way delay equals RTT/2.
    clocks = read(directory / "clock.json")
    stamps = [clocks[name] for name in ("before", "after")]
    lower = max(s["t"] - int(s["device"]) / 1000 for s in stamps)
    upper = min(s["end"] - int(s["device"]) / 1000 for s in stamps)
    if lower > upper or upper - lower > 1.5:
        raise ValueError("Clock offset changed or measurements are too imprecise")
    return lower, upper


def event_time(line, reference):
    # Threadtime omits the year. Resolve December/January against the trial.
    candidates = []
    for year in (reference.year - 1, reference.year, reference.year + 1):
        try:
            value = dt.datetime.strptime(f"{year}-{line[:18]}", "%Y-%m-%d %H:%M:%S.%f")
        except ValueError:
            continue
        candidates.append(value.replace(tzinfo=reference.tzinfo))
    if not candidates:
        raise ValueError("Missing Android threadtime timestamp")
    return min(candidates, key=lambda value: abs(value - reference)).timestamp()


def report(directory, offset_minutes):
    state = read(directory / "restart-live.json")
    if state["old_exit"] != 0 or state["pid"] == state["previous"]:
        raise ValueError("Missing clean desktop process replacement")
    lower, upper = elapsed_bounds(directory)
    zone = dt.timezone(dt.timedelta(minutes=offset_minutes))
    start = state["begin"]
    reference = dt.datetime.fromtimestamp(start, tz=zone)
    before = (directory / "before-restart.log").read_text().splitlines()
    after = (directory / "restart-android.log").read_text().splitlines()
    previous = {line.split()[2] for line in before if "claudex_peer: " in line}
    if len(previous) != 1:
        raise ValueError("Need one retained Android process")
    seen = set(before)
    first = {}
    events = []
    for line in after:
        if line in seen or "claudex_peer: " not in line:
            continue
        if line.split()[2] not in previous:
            raise ValueError("Android process changed")
        relative = event_time(line, reference) - start
        if relative + lower <= 0:
            continue
        message = line.split("claudex_peer: ", 1)[1]
        event = {
            "ms_from_quit_min": round((relative + lower) * 1000),
            "ms_from_quit_max": round((relative + upper) * 1000),
        }
        match = re.fullmatch(r"(metrics|list) (\d+)ms \w+->\w+ ok=true", message)
        if match:
            event["action"] = match[1]
            event["request_ms"] = int(match[2])
            first.setdefault(match[1], event)
        elif "transport_error" in message:
            event["action"] = "transport_error"
            failure = re.fullmatch(r"(\w+) (\d+)ms transport_error deadline=(true|false)", message)
            if failure:
                event.update(
                    operation=failure[1],
                    request_ms=int(failure[2]),
                    deadline=failure[3] == "true",
                )
        elif message == "requesting list after route recovery":
            event["action"] = "early_list_requested"
        elif message.startswith("recovery path="):
            event.update(action="recovery", path=message.split("=", 1)[1])
        else:
            continue
        events.append(event)
    if set(first) != {"metrics", "list"}:
        raise ValueError("Incomplete trace: both successful post-quit reads are required")
    files = ["clock.json", "restart-live.json", "before-restart.log", "restart-android.log"]
    return {
        "desktop_sha256": state["sha256"].lower(),
        "android_pid": int(next(iter(previous))),
        "first": first,
        "events": events,
        "sha256": {name: hashlib.sha256((directory / name).read_bytes()).hexdigest() for name in files},
    }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trial", type=Path, nargs="+")
    parser.add_argument("--device-utc-offset-minutes", type=int, required=True)
    args = parser.parse_args()
    print(json.dumps([report(d, args.device_utc_offset_minutes) for d in args.trial], indent=2))

