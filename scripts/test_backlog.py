"""Tests of scripts/backlog.py: the checks of the task list, what may start next and the change of a status."""

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path

import backlog

REPOSITORY = Path(__file__).resolve().parent.parent


def task(name, status="todo", touches=("cicada",), after=(), **more):
    return {"id": name, "status": status, "phase": 1, "touches": list(touches), "after": list(after),
            "title": f"Task {name}", "brief": f"{name}.md", **more}


class BacklogTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        (self.root / "backlog" / "briefs").mkdir(parents=True)

    def write(self, *tasks):
        for one in tasks:
            (self.root / "backlog" / "briefs" / one["brief"]).write_text(f"# {one['id']}\n")
        data = {"phases": {"1": "First"}, "tasks": list(tasks)}
        (self.root / "backlog" / "tasks.json").write_text(backlog.dump(data))
        return data

    def run_command(self, *argv):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = backlog.main(list(argv), self.root)
        return code, out.getvalue(), err.getvalue()

    def test_the_backlog_of_this_repository_is_sound(self):
        self.assertEqual(backlog.problems(REPOSITORY, backlog.load(REPOSITORY)), [])

    def test_the_file_holds_one_task_per_line_and_reads_back(self):
        data = self.write(task("A"), task("B", after=["A"], design=True))
        text = (self.root / "backlog" / "tasks.json").read_text()
        self.assertEqual(json.loads(text), data)
        self.assertEqual(sum('"id"' in line for line in text.splitlines()), 2)

    def test_a_task_waits_for_what_it_comes_after(self):
        data = self.write(task("A", touches=["x"]), task("B", touches=["y"], after=["A"]))
        self.assertEqual([t["id"] for t in backlog.pick(data["tasks"], 3)], ["A"])
        data["tasks"][0]["status"] = "done"
        self.assertEqual([t["id"] for t in backlog.pick(data["tasks"], 3)], ["B"])

    def test_tasks_that_touch_the_same_thing_do_not_start_together(self):
        data = self.write(task("A"), task("B"), task("C", touches=["cicada-app"]), task("D", touches=["ts"]))
        self.assertEqual([t["id"] for t in backlog.pick(data["tasks"], 3)], ["A", "C", "D"])
        self.assertEqual([t["id"] for t in backlog.pick(data["tasks"], 2)], ["A", "C"])
        data["tasks"][2]["status"] = "doing"
        self.assertEqual([t["id"] for t in backlog.pick(data["tasks"], 3)], ["A", "D"])

    def test_a_task_that_touches_everything_is_built_alone(self):
        data = self.write(task("A", touches=["*"]), task("B", touches=["ts"]))
        self.assertEqual([t["id"] for t in backlog.pick(data["tasks"], 3)], ["A"])
        data["tasks"][0]["status"] = "doing"
        self.assertEqual(backlog.pick(data["tasks"], 3), [])

    def test_a_task_that_touches_everything_holds_the_line(self):
        data = self.write(task("A", touches=["x"]), task("B", touches=["*"]), task("C", touches=["ts"]))
        self.assertEqual([t["id"] for t in backlog.pick(data["tasks"], 3)], ["A"])
        data["tasks"][0]["status"] = "doing"
        self.assertEqual(backlog.pick(data["tasks"], 3), [])
        data["tasks"][0]["status"] = "done"
        self.assertEqual([t["id"] for t in backlog.pick(data["tasks"], 3)], ["B"])

    def test_set_changes_the_status_of_one_task_only(self):
        self.write(task("A"), task("B"))
        before = (self.root / "backlog" / "tasks.json").read_text().splitlines()
        self.assertEqual(self.run_command("set", "B", "blocked", "--note", "needs the owner")[0], 0)
        after = (self.root / "backlog" / "tasks.json").read_text().splitlines()
        self.assertEqual([n for n, (old, new) in enumerate(zip(before, after)) if old != new], [4])
        self.assertEqual(self.run_command("set", "B", "todo")[0], 0)
        self.assertEqual((self.root / "backlog" / "tasks.json").read_text().splitlines(), before)

    def test_a_blocked_task_needs_a_note(self):
        self.write(task("A"))
        code, _, err = self.run_command("set", "A", "blocked")
        self.assertEqual(code, 1)
        self.assertIn("needs a note", err)

    def test_what_is_wrong_is_named(self):
        data = self.write(task("A", after=["Z"]), task("A"), task("C", status="later"), task("D", touches=[]))
        (self.root / "backlog" / "briefs" / "stray.md").write_text("x\n")
        (self.root / "backlog" / "briefs" / "D.md").unlink()
        found = "\n".join(backlog.problems(self.root, data))
        for part in ("A: comes after Z, which is no task", "A: the id is used more than once",
                     "C: the status later is not one of", "D: `touches` names nothing",
                     "D: the brief backlog/briefs/D.md does not exist", "stray.md: no task names this brief"):
            self.assertIn(part, found)

    def test_a_circle_of_tasks_is_refused(self):
        data = self.write(task("A", after=["B"]), task("B", after=["A"]))
        self.assertIn("A: comes after itself through `after`", backlog.problems(self.root, data))
        self.assertEqual(self.run_command("check")[0], 1)

    def test_the_state_names_what_is_in_work_and_what_is_next(self):
        self.write(task("A", status="doing"), task("B", touches=["ts"]), task("C", status="done"))
        code, out, _ = self.run_command()
        self.assertEqual(code, 0)
        self.assertIn("phase 1: First: 1/3 done", out)
        self.assertRegex(out, r"doing:\n  A ")
        self.assertRegex(out, r"next:\n  B ")


if __name__ == "__main__":
    unittest.main()
