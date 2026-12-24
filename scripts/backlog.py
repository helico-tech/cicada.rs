#!/usr/bin/env python3
"""The task list of this repository: what is done, what is in work and what to start next (ADR 0109).

`backlog/tasks.json` holds the tasks in order. `backlog/briefs/<brief>` says what a task is and how to check it.
`backlog/progress.md` holds the notes of the work loop.

    python3 scripts/backlog.py                  the state: counts per phase, tasks in work, blocked tasks, what is next
    python3 scripts/backlog.py next [-n N]      up to N tasks to start now (default 3)
    python3 scripts/backlog.py show ID          one task and its brief
    python3 scripts/backlog.py set ID STATUS [--note TEXT]   change the status of one task
    python3 scripts/backlog.py check            the file is sound

A task is ready when its status is `todo` and every task in its `after` is `done`. `next` takes ready tasks in the
order of the file and leaves out a task that touches what a task in work, or one already chosen, touches. A task that
touches `*` is built alone: it waits until nothing is in work, and nothing after it in the file starts before it.
"""

import argparse
import json
import sys
from pathlib import Path

STATUSES = ("todo", "doing", "blocked", "done", "dropped")
FIELDS = ("id", "status", "phase", "touches", "after", "title", "brief", "design", "note")
REQUIRED = ("id", "status", "phase", "touches", "after", "title", "brief")


class BacklogError(Exception):
    """What is wrong with the backlog, as one message per line."""


def load(root):
    """The backlog under `root`, as parsed JSON."""
    path = root / "backlog" / "tasks.json"
    try:
        return json.loads(path.read_text())
    except (OSError, ValueError) as error:
        raise BacklogError(f"{path}: {error}") from error


def dump(data):
    """The text of the file: one task per line, so that a change of status is a change of one line."""
    lines = ["{", '  "phases": ' + json.dumps(data["phases"], ensure_ascii=False) + ",", '  "tasks": [']
    tasks = [json.dumps({k: t[k] for k in FIELDS if k in t}, ensure_ascii=False) for t in data["tasks"]]
    lines += ["    " + task + ("," if n < len(tasks) - 1 else "") for n, task in enumerate(tasks)]
    return "\n".join(lines + ["  ]", "}"]) + "\n"


def problems(root, data):
    """Everything that is wrong with the backlog under `root`."""
    found = []
    tasks = data.get("tasks")
    if not isinstance(data.get("phases"), dict) or not isinstance(tasks, list):
        return ["tasks.json needs an object `phases` and a list `tasks`"]
    ids = [task.get("id") for task in tasks]
    briefs = set()
    for task in tasks:
        name = task.get("id", "?")
        found += [f"{name}: the field {key} is missing" for key in REQUIRED if key not in task]
        found += [f"{name}: the field {key} is not known" for key in task if key not in FIELDS]
        if any(key not in task for key in REQUIRED):
            continue
        if ids.count(name) > 1:
            found.append(f"{name}: the id is used more than once")
        if task["status"] not in STATUSES:
            found.append(f"{name}: the status {task['status']} is not one of {', '.join(STATUSES)}")
        if str(task["phase"]) not in data["phases"]:
            found.append(f"{name}: the phase {task['phase']} has no name in `phases`")
        if not task["touches"] or not isinstance(task["touches"], list):
            found.append(f"{name}: `touches` names nothing")
        found += [f"{name}: comes after {other}, which is no task" for other in task["after"] if other not in ids]
        if task["status"] == "blocked" and not task.get("note"):
            found.append(f"{name}: a blocked task needs a note that says what blocks it")
        briefs.add(task["brief"])
        if not (root / "backlog" / "briefs" / task["brief"]).is_file():
            found.append(f"{name}: the brief backlog/briefs/{task['brief']} does not exist")
    folder = root / "backlog" / "briefs"
    found += [f"backlog/briefs/{path.name}: no task names this brief"
              for path in sorted(folder.glob("*.md")) if path.name not in briefs]
    by_id = {task["id"]: task for task in tasks if "id" in task}
    for name in by_id:
        seen, stack = set(), [name]
        while stack:
            for other in by_id.get(stack.pop(), {}).get("after", []):
                if other == name:
                    found.append(f"{name}: comes after itself through `after`")
                    stack = []
                    break
                if other not in seen:
                    seen.add(other)
                    stack.append(other)
    return found


def ready(tasks):
    """The tasks that can start: `todo`, and everything they come after is done or dropped."""
    status = {task["id"]: task["status"] for task in tasks}
    return [t for t in tasks if t["status"] == "todo" and all(status[o] in ("done", "dropped") for o in t["after"])]


def meets(first, second):
    """Whether two tasks touch the same thing; `*` meets everything."""
    return "*" in first or "*" in second or bool(set(first) & set(second))


def pick(tasks, count):
    """Up to `count` tasks to start now, in the order of the file, none touching what another or one in work does."""
    taken = [task["touches"] for task in tasks if task["status"] == "doing"]
    chosen = []
    for task in ready(tasks):
        if len(chosen) >= count:
            break
        if "*" in task["touches"]:
            # It holds the line: it starts once nothing is in work, and nothing after it starts before it.
            if not taken:
                chosen.append(task)
            break
        if not any(meets(task["touches"], other) for other in taken):
            chosen.append(task)
            taken.append(task["touches"])
    return chosen


def line(task):
    """One task as a line of text."""
    mark = " (design first)" if task.get("design") else ""
    note = f" — {task['note']}" if task.get("note") else ""
    return f"  {task['id']:<4} {task['title']}{mark}  [{', '.join(task['touches'])}]{note}"


def state(data):
    """The state of the backlog as text."""
    tasks, out = data["tasks"], []
    for phase, name in data["phases"].items():
        mine = [task for task in tasks if str(task["phase"]) == phase]
        done = sum(task["status"] in ("done", "dropped") for task in mine)
        out.append(f"phase {phase}: {name}: {done}/{len(mine)} done")
    for status in ("doing", "blocked"):
        mine = [line(task) for task in tasks if task["status"] == status]
        out += [f"{status}:"] + mine if mine else []
    out += ["next:"] + [line(task) for task in pick(tasks, 3)]
    waiting = [task for task in tasks if task["status"] == "todo"]
    if not waiting and not any(task["status"] == "doing" for task in tasks):
        out.append("nothing is left to start")
    return "\n".join(out)


def main(argv=None, root=None):
    """Run one command; the exit code is 1 when the backlog is wrong or the command cannot be done."""
    root = root or Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command")
    commands.add_parser("check")
    commands.add_parser("next").add_argument("-n", type=int, default=3)
    commands.add_parser("show").add_argument("id")
    setter = commands.add_parser("set")
    setter.add_argument("id")
    setter.add_argument("status", choices=STATUSES)
    setter.add_argument("--note")
    args = parser.parse_args(argv)
    try:
        data = load(root)
        wrong = problems(root, data)
        if wrong:
            raise BacklogError("\n".join(wrong))
        tasks = data["tasks"]
        if args.command == "check":
            print(f"{len(tasks)} tasks, sound")
        elif args.command == "next":
            print("\n".join(line(task) for task in pick(tasks, args.n)) or "nothing can start now")
        elif args.command in ("show", "set"):
            task = next((task for task in tasks if task["id"] == args.id), None)
            if task is None:
                raise BacklogError(f"{args.id} is no task")
            if args.command == "show":
                print(json.dumps(task, indent=2, ensure_ascii=False))
                print((root / "backlog" / "briefs" / task["brief"]).read_text())
            else:
                task["status"] = args.status
                task.pop("note", None)
                if args.note:
                    task["note"] = args.note
                wrong = problems(root, data)
                if wrong:
                    raise BacklogError("\n".join(wrong))
                (root / "backlog" / "tasks.json").write_text(dump(data))
                print(line(task).strip(), "->", args.status)
        else:
            print(state(data))
    except BacklogError as error:
        print(error, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
