"""The memory check before the Docker tests of the gate, with a faked answer of Docker."""

from contextlib import redirect_stderr
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parent
sys.path.insert(0, str(SCRIPTS))
import docker_memory  # noqa: E402


class WaitTests(unittest.TestCase):
    def wait(self, *answers):
        """The result for these answers in turn, of which the last one repeats, and the seconds waited."""
        left, slept = list(answers), []

        def read():
            answer = left.pop(0) if len(left) > 1 else left[0]
            if isinstance(answer, Exception):
                raise answer
            return answer

        with redirect_stderr(io.StringIO()):
            return docker_memory.wait_for_memory(read, slept.append), sum(slept)

    def test_enough_memory_starts_at_once(self):
        self.assertEqual(self.wait(docker_memory.NEEDED), (None, 0))

    def test_too_little_memory_stops_after_the_wait_and_says_so(self):
        problem, waited = self.wait(docker_memory.NEEDED - 1)
        self.assertIn(f"{docker_memory.NEEDED - 1} MB of memory available", problem)
        self.assertIn(f"needs {docker_memory.NEEDED} MB", problem)
        self.assertEqual(waited, docker_memory.WAIT)

    def test_memory_that_comes_back_ends_the_wait(self):
        self.assertEqual(self.wait(100, 200, docker_memory.NEEDED + 1), (None, 2 * docker_memory.PAUSE))

    def test_no_answer_stops_at_once(self):
        self.assertEqual(self.wait(docker_memory.Unknown("no Docker")), ("no Docker", 0))


class DockerTests(unittest.TestCase):
    def run_with(self, docker: str) -> subprocess.CompletedProcess:
        """The script with a fake `docker` on its PATH."""
        with tempfile.TemporaryDirectory() as temp:
            fake = Path(temp) / "docker"
            fake.write_text(f"#!/bin/sh\n{docker}\n")
            fake.chmod(0o755)
            return subprocess.run([sys.executable, "-B", str(SCRIPTS / "docker_memory.py")], capture_output=True,
                                  text=True, env={**os.environ, "PATH": f"{temp}{os.pathsep}{os.environ['PATH']}"})

    def test_the_answer_of_docker_is_read_in_megabytes(self):
        done = self.run_with("printf 'MemTotal:  8113628 kB\\nMemFree:  1024 kB\\nMemAvailable:  6144000 kB\\n'")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("6000 MB available", done.stderr)

    def test_a_docker_that_fails_stops_the_gate_with_its_message(self):
        done = self.run_with("echo 'no daemon here' >&2; exit 1")
        self.assertEqual(done.returncode, 1)
        self.assertIn("no daemon here", done.stderr)


if __name__ == "__main__":
    unittest.main()
