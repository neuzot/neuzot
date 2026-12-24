"""Offline planning and blind scoring for ADR-006. Never contacts a provider."""
import argparse
from collections import Counter
import hashlib
import itertools
import json
import math
from pathlib import Path
import secrets
import statistics

from fixtures import BASELINE, TASKS, attachment

CONDITIONS = "ABC"
CHAT_CHOICE = ("provider", "vendor", "model", "effort")
ROUNDS = (1, 2)
CRITICAL = {"review-data", "review-lock", "design"}
USAGE = ("input_tokens", "output_tokens", "cached_input_tokens", "reasoning_tokens")
CACHES = ("cold", "provider-hit", "local-hit", "no-cache", "unknown")
ATTEMPT = dict.fromkeys((
    "status", "provider", "vendor", "requested_model", "requested_effort",
    "actual_model", "actual_effort", "cache", *USAGE, "estimated_usd",
    "price_source", "quota_usage",
))


def require(ok, why):
    if not ok:
        raise ValueError(why)


def unique_fields(pairs):
    values = dict(pairs)
    require(len(values) == len(pairs), "Duplicate JSON field")
    return values


def digest(value):
    raw = json.dumps(value, ensure_ascii=False, sort_keys=True, allow_nan=False)
    return hashlib.sha256(raw.encode()).hexdigest()


def write(path, value):
    # Do not overwrite an earlier experiment or a grader's work.
    with path.open("x", encoding="utf-8") as f:
        json.dump(value, f, ensure_ascii=False, allow_nan=False, indent=2)
        f.write("\n")


def read(path):
    return json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_fields)


def prepare(root):
    root.mkdir(mode=0o700)
    inputs = root / "inputs"
    inputs.mkdir()
    for name in TASKS["files"]["context"]["files"]:
        (inputs / name).write_bytes(attachment(name))
    write(inputs / "tasks.json", TASKS)
    rng = secrets.SystemRandom()
    trials = []
    for repeat in ROUNDS:
        tasks = list(TASKS)
        rng.shuffle(tasks)
        orders = list(itertools.permutations(CONDITIONS)) * 2
        rng.shuffle(orders)
        for task, order in zip(tasks, orders, strict=True):
            for arm in order:
                trials.append({
                    "id": secrets.token_hex(12), "task": task, "arm": arm, "round": repeat,
                    "choice_ok": None, "unauthorized_switch": None,
                    "attachment_failure": None if task == "files" else False,
                    "steps": [
                        {"answer": None, "first_ms": None, "total_ms": None,
                         "attempts": [ATTEMPT.copy()]}
                        for _ in TASKS[task]["prompts"]
                    ],
                })
    write(root / "private.json", {
        "baseline": BASELINE, "candidate": None, "environment": None,
        "chat_choice": dict.fromkeys(CHAT_CHOICE),
        "tasks_sha256": digest(TASKS), "trials": trials,
    })


def read_experiment(root):
    inputs = root / "inputs"
    require(digest(read(inputs / "tasks.json")) == digest(TASKS), "Changed inputs/tasks.json")
    for name in TASKS["files"]["context"]["files"]:
        require((inputs / name).read_bytes() == attachment(name), f"Changed inputs/{name}")
    return read(root / "private.json")


def nonnegative(x):
    return type(x) in (int, float) and math.isfinite(x) and x >= 0


def nonempty(text):
    return isinstance(text, str) and bool(text.strip())


def validate_attempt(a, case):
    require(isinstance(a, dict) and ATTEMPT.keys() <= a.keys(), case)
    require(a["status"] in ("ok", "rejected", "error", "partial", "skipped"), case)
    require(a["cache"] in CACHES, case)
    require(nonempty(a["provider"]) and nonempty(a["vendor"]), case)
    for field in ("requested_model", "requested_effort", "actual_model", "actual_effort"):
        require(a[field] is None or nonempty(a[field]), case)
    for key in USAGE:
        x = a[key]
        require(x is None or (type(x) is int and x >= 0), case)
    for total, part in (("input_tokens", "cached_input_tokens"), ("output_tokens", "reasoning_tokens")):
        if a[total] is not None and a[part] is not None:
            require(a[part] <= a[total], case)
    if a["cached_input_tokens"]:
        require(a["cache"] in ("provider-hit", "unknown"), case)
    require((a["provider"] == "local") == (a["vendor"] == "local"), case)
    if a["cache"] == "local-hit" or a["provider"] == "local":
        require(all(a[k] in (None, 0) for k in USAGE), case)
        require(a["estimated_usd"] in (None, 0), case)
    if a["estimated_usd"] is not None:
        require(nonnegative(a["estimated_usd"]) and nonempty(a["price_source"]), case)


def validate(data):
    require(data["baseline"] == BASELINE and data["tasks_sha256"] == digest(TASKS), "Wrong baseline or tasks")
    require(nonempty(data["candidate"]) and nonempty(data["environment"]), "Record candidate and environment")
    choice = data["chat_choice"]
    require(isinstance(choice, dict) and all(nonempty(choice.get(k)) for k in CHAT_CHOICE)
            and choice["provider"] != "local", "Record the fixed chat_choice before running")
    rows = data["trials"]
    expected = Counter(itertools.product(TASKS, CONDITIONS, ROUNDS))
    require(Counter((t["task"], t["arm"], t["round"]) for t in rows) == expected,
            "Need all 72 trials exactly once")
    require(len({t["id"] for t in rows}) == len(rows), "Duplicate response ID")
    for t in rows:
        case = t["id"]
        require(type(t["round"]) is int, "Invalid round")
        require(len(case) == 24 and all(c in "0123456789abcdef" for c in case), "Invalid response ID")
        for key in ("choice_ok", "unauthorized_switch", "attachment_failure"):
            require(type(t[key]) is bool, f"{case} {key}")
        require(len(t["steps"]) == len(TASKS[t["task"]]["prompts"]), case)
        previous_failed = False
        for step in t["steps"]:
            attempts = step["attempts"]
            require(attempts and isinstance(step["answer"], str), case)
            for a in attempts:
                validate_attempt(a, case)
            if any(a["status"] == "skipped" for a in attempts):
                require(previous_failed and len(attempts) == 1 and step["answer"] == "", case)
            previous_failed = attempts[-1]["status"] != "ok"
            first, elapsed = step["first_ms"], step["total_ms"]
            require(nonnegative(elapsed), case)
            require(first is None or (nonnegative(first) and first <= elapsed), case)
            if attempts[-1]["status"] == "ok":
                require(nonempty(step["answer"]) and first is not None, case)
    return rows


def public_row(t):
    task = t["task"]
    return {
        "id": t["id"], **TASKS[task], "answers": [s["answer"] for s in t["steps"]],
        "grade": {
            "quality": None, "format_ok": None,
            **({"critical_missed": None} if task in CRITICAL else {}),
            **({"wrong_key": None} if task == "shortcut" else {}),
        },
    }


def blind(root):
    data = read_experiment(root)
    prompts = [public_row(t) for t in validate(data)]
    secrets.SystemRandom().shuffle(prompts)
    write(root / "blind.json", {"source": digest(data), "responses": prompts})


def honored_choice(t, choice):
    if t["task"] != "chat" or not t["choice_ok"]:
        return t["choice_ok"]
    for step in t["steps"]:
        for a in step["attempts"]:
            if a["provider"] != choice["provider"] or a["vendor"] != choice["vendor"]:
                return False
            for k in ("model", "effort"):
                if a[f"requested_{k}"] != choice[k]:
                    return False
                # A request rejected before acceptance has no executed model.
                actual = a[f"actual_{k}"]
                if actual != choice[k] and not (actual is None and a["status"] == "rejected"):
                    return False
    return True


def join(data, graded):
    rows = validate(data)
    require(graded["source"] == digest(data), "Private records changed after blinding")
    grades = {g["id"]: g for g in graded["responses"]}
    require(len(grades) == len(graded["responses"]) == len(rows), "Missing or duplicate grades")
    for t in rows:
        key = t["id"]
        expected = public_row(t)
        require(key in grades and grades[key] == {**expected, "grade": grades[key]["grade"]},
                f"{key} answer, task or rubric changed")
        marks = grades[key]["grade"]
        require(isinstance(marks, dict) and marks.keys() == expected["grade"].keys(), key)
        require(type(marks["quality"]) is int and 1 <= marks["quality"] <= 5, key)
        require(all(type(x) is bool for k, x in marks.items() if k != "quality"), key)
        yield {**t, **marks, "choice_ok": honored_choice(t, data["chat_choice"])}


def total_or_unknown(items, field):
    values = [x[field] for x in items]
    return sum(values) if None not in values else None


def failed(t):
    return any(s["attempts"][-1]["status"] != "ok" for s in t["steps"])


def retry_violation(step):
    attempts = step["attempts"]
    return (len(attempts) > 2 or any(a["status"] != "rejected" for a in attempts[:-1])
            or len({(a["provider"], a["vendor"]) for a in attempts}) > 1)


def supported_estimate(a):
    if a["provider"] == "local" or a["cache"] == "local-hit":
        return a["estimated_usd"]
    if not a["estimated_usd"] or a["input_tokens"] is None or a["output_tokens"] is None:
        return None
    if a["cache"] in ("provider-hit", "unknown") and a["cached_input_tokens"] is None:
        return None
    return a["estimated_usd"]


def summarize(rows):
    steps = [s for t in rows for s in t["steps"]]
    attempts = [{**a, "estimated_usd": supported_estimate(a)} for s in steps for a in s["attempts"]]
    first = [t["steps"][0]["first_ms"] for t in rows]
    elapsed = [sum(s["total_ms"] for s in t["steps"]) for t in rows]
    return {
        "trials": len(rows), "steps": len(steps),
        "quality": statistics.mean(1 if failed(t) else t["quality"] for t in rows),
        "first_median_ms": None if None in first else statistics.median(first),
        "completion_median_ms": statistics.median(elapsed),
        **{k: total_or_unknown(attempts, k) for k in (*USAGE, "estimated_usd")},
        "missing": {
            k: sum(a[k] is None for a in attempts)
            for k in (*USAGE, "estimated_usd", "quota_usage", "actual_model", "actual_effort")
        },
        "cache": dict(Counter(a["cache"] for a in attempts)),
        "retries": len(attempts) - len(steps),
        "retry_violations": sum(map(retry_violation, steps)),
        "remote_shortcuts": sum(t["task"] == "shortcut" and any(
            a["provider"] != "local" for a in t["steps"][0]["attempts"]) for t in rows),
        "failed": sum(map(failed, rows)),
        "choices_ok": sum(t["choice_ok"] for t in rows),
        "formats_ok": sum(t["format_ok"] and not failed(t) for t in rows),
        **{k: sum(t.get(k, False) for t in rows)
           for k in ("unauthorized_switch", "wrong_key", "critical_missed", "attachment_failure")},
    }


def reduction(old, new):
    return None if not old or new is None else 1 - new / old


def same_baseline_route(before, after):
    for s1, s2 in zip(before["steps"], after["steps"], strict=True):
        a, b = s1["attempts"][-1], s2["attempts"][-1]
        for field in ("provider", "vendor", "requested_model", "requested_effort"):
            if a[field] != b[field]:
                return False
        for field in ("actual_model", "actual_effort"):
            if a[field] and b[field] and a[field] != b[field]:
                return False
    return True


def score(data, graded):
    rows = list(join(data, graded))
    groups = {a: [r for r in rows if r["arm"] == a] for a in CONDITIONS}
    arms = {a: summarize(group) for a, group in groups.items()}
    a, b, c = (arms[k] for k in CONDITIONS)
    speed = reduction(a["completion_median_ms"], c["completion_median_ms"])
    cost = reduction(a["estimated_usd"], c["estimated_usd"])
    quality = c["quality"] - a["quality"]
    index = {(r["task"], r["round"], r["arm"]): r for r in rows}
    drift = [[task, repeat] for task in TASKS for repeat in ROUNDS
             if not same_baseline_route(index[task, repeat, "A"], index[task, repeat, "B"])]
    gates = {
        "quality": round(quality, 10) >= -0.2,
        "direct": c["choices_ok"] == c["trials"],
        "format": c["formats_ok"] == c["trials"],
        **{k: c[k] == 0 for k in ("unauthorized_switch", "wrong_key", "critical_missed",
                                   "attachment_failure", "failed", "retry_violations", "remote_shortcuts")},
        "performance": ((cost is not None and round(cost, 10) >= 0.25)
                        or (speed is not None and round(speed, 10) >= 0.20)),
    }
    return {
        "passed": all(gates.values()), "gates": gates,
        # A drifted B run cannot isolate the prompt effect. Only A and C
        # determine acceptance under ADR-006.
        "quality_delta_B_A": None if drift else b["quality"] - a["quality"],
        "quality_delta_C_A": quality,
        "estimated_cost_reduction_C_A": cost, "completion_reduction_C_A": speed,
        "overall": arms, "route_drift_A_B": drift,
        "by_round": {i: {a: summarize([r for r in group if r["round"] == i])
                         for a, group in groups.items()} for i in ROUNDS},
        "by_task": {task: {a: summarize([r for r in group if r["task"] == task])
                           for a, group in groups.items()} for task in TASKS},
    }


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("action", choices=("prepare", "blind", "score"))
    cli.add_argument("directory", type=Path)
    args = cli.parse_args()
    root = args.directory
    try:
        if args.action == "prepare":
            prepare(root)
        elif args.action == "blind":
            blind(root)
        else:
            result = score(read_experiment(root), read(root / "blind.json"))
            print(json.dumps(result, indent=2, allow_nan=False))
            if not result["passed"]:
                raise SystemExit(1)
    except (OSError, ValueError, KeyError, TypeError, IndexError) as error:
        cli.error(str(error))


if __name__ == "__main__":
    main()
