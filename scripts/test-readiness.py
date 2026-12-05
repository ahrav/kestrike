#!/usr/bin/env python3
"""Run every case of the readiness self-test: `python3 scripts/test-readiness.py`.

The cases stand by subject in the files of `scripts/readiness_tests/` that PARTS names. `support.py` in that directory
holds the fixtures and helpers they share, and no case; its docstring states the base record and the contexts the
cases run against. This file imports each case file and hands its cases to unittest through the `load_tests` hook, so
the one command runs them all.

The cases of this file hold that set in place. No file of it holds more than half of the bytes `scripts/readiness.py`
reads of a source (`INPUT_LIMIT`), so a file that nears the bound is cut before a case that names it as a source can
fail on its size, and before two changes that each add cases to it can pass the bound together. Every `.py` file of
the directory but those of SHARED gives the run a case, so a file added there and left out of PARTS fails the run.

`-k NAME` selects the cases whose name holds NAME. A case or a file is also selected by its full name, as
`readiness_tests.judge.Judge.test_a_floor_item_admits_no_exception` or `readiness_tests.judge`."""
import importlib
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))

import readiness_tests.support

PACKAGE = SCRIPTS / "readiness_tests"
PARTS = ("record", "runbook_index", "runbook_bind_wave", "runbook_slots_holds", "runbook_census_activation",
         "route_guides", "gamedays", "judge")
SHARED = ("__init__", "support")
MODULES = [importlib.import_module(f"readiness_tests.{name}") for name in PARTS]


def load_tests(loader, tests, pattern):
    """unittest's hook for this file: the cases of this file, then the cases of each file PARTS names."""
    for module in MODULES:
        tests.addTests(loader.loadTestsFromModule(module))
    return tests


def cases(suite):
    """Each case of `suite`, through the suites it nests."""
    for member in suite:
        if isinstance(member, unittest.TestSuite):
            yield from cases(member)
        else:
            yield member


def oversize(files, limit):
    """The name and size of each file of `files` that holds more than `limit` bytes."""
    return [(path.name, path.stat().st_size) for path in files if path.stat().st_size > limit]


def unloaded(directory, suite):
    """The `.py` files of `directory`, those of SHARED apart, whose module gives `suite` no case."""
    loaded = {type(case).__module__.rpartition(".")[2] for case in cases(suite)}
    return sorted(path.name for path in directory.glob("*.py") if path.stem not in (*SHARED, *loaded))


class Files(unittest.TestCase):
    def test_no_file_of_the_self_test_holds_more_than_half_of_the_bytes_the_check_reads_of_a_source(self):
        limit = readiness_tests.support.rd.INPUT_LIMIT // 2
        self.assertEqual(oversize([Path(__file__), *sorted(PACKAGE.glob("*.py"))], limit), [])
        # The bound is inclusive: a file of exactly `limit` bytes passes and one byte more is named with its size.
        with tempfile.TemporaryDirectory(prefix="readiness-files-") as temp:
            at, over = Path(temp) / "at.py", Path(temp) / "over.py"
            at.write_bytes(b"#" * limit)
            over.write_bytes(b"#" * (limit + 1))
            self.assertEqual(oversize([at, over], limit), [("over.py", limit + 1)])

    def test_every_file_beside_the_case_files_gives_the_run_a_case(self):
        suite = load_tests(unittest.TestLoader(), unittest.TestSuite(), None)
        self.assertEqual(unloaded(PACKAGE, suite), [])
        # A directory that holds the same file names and one more: the added file gives the run no case.
        with tempfile.TemporaryDirectory(prefix="readiness-files-") as temp:
            for name in (*SHARED, *PARTS):
                (Path(temp) / f"{name}.py").touch()
            self.assertEqual(unloaded(Path(temp), suite), [])
            (Path(temp) / "added.py").touch()
            self.assertEqual(unloaded(Path(temp), suite), ["added.py"])


if __name__ == "__main__":
    unittest.main()
