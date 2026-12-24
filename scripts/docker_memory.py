#!/usr/bin/env python3
"""Wait until Docker has the memory that the end-to-end suite needs, or stop with a message that says it has not.

    python3 scripts/docker_memory.py

Docker can be one virtual machine that several projects share. When it runs out of memory, its kernel kills processes
of any container. The gate runs this check before the suite. A small container prints /proc/meminfo, which shows the
memory of the whole machine under Docker and not of the container, so it works for Colima, Docker Desktop and Linux.
It looks once, at the start: what another project starts later is not seen. Standard library only.
"""

from __future__ import annotations

import re
import subprocess
import sys
import time

# MB that must be available. backlog/briefs/A34-spare-the-shared-docker-vm.md has the measurements behind it.
NEEDED = 3000
WAIT = 900  # seconds to wait for it
PAUSE = 30  # seconds between two looks
MEMINFO = ["docker", "run", "--rm", "--memory", "32m", "--network", "none", "alpine:3", "cat", "/proc/meminfo"]


class Unknown(Exception):
    """Docker gave no answer to read the memory from."""


def available() -> int:
    """The available memory in MB of the machine that Docker's containers run on."""
    try:
        done = subprocess.run(MEMINFO, stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=120)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise Unknown(f"cannot ask Docker for its memory: {error}") from error
    found = re.search(r"^MemAvailable:\s+(\d+) kB$", done.stdout, re.MULTILINE)
    if done.returncode or not found:
        raise Unknown(f"cannot read Docker's memory (exit {done.returncode}): {(done.stderr or done.stdout).strip()}")
    return int(found[1]) // 1024


def wait_for_memory(read=available, sleep=time.sleep) -> str | None:
    """None once enough memory is available, else why the suite must not start."""
    for left in range(WAIT, -1, -PAUSE):
        try:
            free = read()
        except Unknown as error:
            return str(error)
        if free >= NEEDED:
            print(f"docker-memory: {free} MB available, {NEEDED} MB needed", file=sys.stderr)
            return None
        if left:
            print(f"docker-memory: {free} MB available, {NEEDED} MB needed; waiting, {left} s left", file=sys.stderr)
            sleep(PAUSE)
    return (f"Docker has {free} MB of memory available and the end-to-end suite needs {NEEDED} MB. Starting it could "
            "make the kernel kill containers of other projects. See `docker stats`, and run the gate again when there "
            "is room: checks that passed are not repeated")


if __name__ == "__main__":
    problem = wait_for_memory()
    if problem:
        sys.exit(f"docker-memory: {problem}")
