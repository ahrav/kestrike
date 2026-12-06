#!/usr/bin/env python3
"""Exercise the read, walk and write guards of hit-gate.py, and its refusal when it runs as a program."""

import errno
import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("hit_gate", ROOT / "scripts/hit-gate.py")
assert SPEC is not None and SPEC.loader is not None
gate = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(gate)


class Files(unittest.TestCase):
    def test_a_read_stops_at_the_limit(self):
        with tempfile.TemporaryDirectory(prefix="hit-gate-") as temp:
            path = Path(temp) / "f"
            path.write_bytes(b"x" * 64)
            with mock.patch.object(gate, "READ_LIMIT", 64):
                self.assertEqual(gate.read_file(path, "file"), b"x" * 64)
            with mock.patch.object(gate, "READ_LIMIT", 63), self.assertRaisesRegex(gate.Refusal, "exceeds 63 bytes"):
                gate.read_file(path, "file")

    def test_a_read_refuses_a_file_over_its_callers_limit_before_reading_it(self):
        with tempfile.TemporaryDirectory(prefix="hit-gate-") as temp:
            path = Path(temp) / "f"
            path.write_bytes(b"x" * 64)
            self.assertEqual(gate.read_file(path, "file", 64), b"x" * 64)
            with mock.patch.object(gate.os, "fdopen", side_effect=AssertionError("the file was read")), \
                    self.assertRaisesRegex(gate.Refusal, "exceeds 63 bytes"):
                gate.read_file(path, "file", 63)

    def test_a_directory_is_refused_by_name(self):
        with tempfile.TemporaryDirectory(prefix="hit-gate-") as temp, \
                self.assertRaisesRegex(gate.Refusal, "is not a regular file"):
            gate.read_file(temp, "file")

    def test_a_read_closes_its_descriptor_once_whatever_ends_it(self):
        with tempfile.TemporaryDirectory(prefix="hit-gate-") as temp:
            path = Path(temp) / "f"
            path.write_bytes(b"x" * 64)
            opened = len(os.listdir("/proc/self/fd"))
            # An interrupt that ends `os.fdopen` once its handle is made, as a signal's does when it arrives before the
            # handle is returned, closes that handle with it. The handle's close leaves the descriptor open, which
            # fstat shows, so the one close that follows succeeds and the interrupt reaches the caller.
            fdopen, close = os.fdopen, os.close

            def dropped(descriptor, *args, **kwargs):
                fdopen(descriptor, *args, **kwargs).close()
                os.fstat(descriptor)
                raise KeyboardInterrupt

            with mock.patch.object(gate.os, "fdopen", side_effect=dropped), self.assertRaises(KeyboardInterrupt):
                gate.read_file(path, "file")
            self.assertEqual(len(os.listdir("/proc/self/fd")), opened)

            # A close that fails once the bytes are read changes no outcome.
            def failed(descriptor):
                close(descriptor)
                raise OSError(errno.EIO, os.strerror(errno.EIO))

            with mock.patch.object(gate.os, "close", side_effect=failed):
                self.assertEqual(gate.read_file(path, "file"), b"x" * 64)
                # Nor does it take the place of a refusal: a file over its limit is refused by name under that close,
                # and the descriptor handed over is closed, so fstat refuses it as EBADF.
                with self.subTest(read="over the limit"):
                    descriptor = os.open(path, os.O_RDONLY)
                    with self.assertRaisesRegex(gate.Refusal, "exceeds 63 bytes"):
                        gate.read_open(descriptor, path, "file", 63)
                    with self.assertRaises(OSError, msg="the descriptor was left open") as probe:
                        os.fstat(descriptor)
                    self.assertEqual(probe.exception.errno, errno.EBADF)
            for refused in (Path(temp), path):
                with self.assertRaises(gate.Refusal):
                    gate.read_file(refused, "file", 63)
            self.assertEqual(len(os.listdir("/proc/self/fd")), opened)

    def test_a_receipt_whose_path_holds_a_parent_step_is_refused_before_anything_is_created(self):
        """`alias/..` names `actual`, the parent of the link's target, where the kernel walks the path, and `tree`
        where the text is folded. A path with a `..` step is refused with or without a link in it, by an absolute
        and a relative name, and neither directory gains a file."""
        with tempfile.TemporaryDirectory(prefix="hit-gate-") as temp:
            tree = Path(temp) / "tree"
            reports, folded, child = tree / "actual" / "reports", tree / "reports", tree / "actual" / "child"
            for directory in (reports, folded, child):
                directory.mkdir(parents=True)
            (tree / "alias").symlink_to(child)
            here = os.getcwd()
            for directory, path in ((temp, f"{tree}/alias/../reports/report.json"),
                                    (temp, "tree/alias/../reports/report.json"),
                                    (temp, f"{tree}/actual/child/../reports/report.json"),
                                    (child, "../reports/report.json")):
                with self.subTest(path=path):
                    os.chdir(directory)
                    try:
                        with mock.patch.object(gate.tempfile, "mkstemp", side_effect=AssertionError("a file was staged")), \
                                self.assertRaisesRegex(gate.Refusal, r"holds a `\.\.` step"):
                            gate.write_receipt(path, "refused\n")
                    finally:
                        os.chdir(here)
                    self.assertEqual((os.listdir(reports), os.listdir(folded)), ([], []))

    def test_a_failed_sync_or_rename_leaves_the_earlier_receipt_and_no_staged_file(self):
        """The sibling stands beside the receipt under a dot name until the rename, and a failed sync or rename
        removes it and raises the failure."""
        with tempfile.TemporaryDirectory(prefix="hit-gate-") as temp:
            path = Path(temp) / "report.json"
            gate.write_receipt(path, "first\n")
            seen = []

            def refuse(source, _target):
                seen.append((sorted(os.listdir(temp)), os.path.basename(source)))
                raise OSError(errno.EIO, "the rename failed")

            for name, fault in (("fsync", OSError(errno.EIO, "the sync failed")), ("replace", refuse)):
                with self.subTest(fails=name):
                    with mock.patch.object(gate.os, name, side_effect=fault), \
                            self.assertRaisesRegex(OSError, f"the {'sync' if name == 'fsync' else 'rename'} failed"):
                        gate.write_receipt(path, "second\n")
                    self.assertEqual(os.listdir(temp), ["report.json"])
                    self.assertEqual(path.read_text(), "first\n")
            (staged, source), = seen
            self.assertEqual(staged, sorted([source, "report.json"]))
            self.assertTrue(source.startswith(".report.json."), source)
            gate.write_receipt(path, "third\n")
            self.assertEqual(os.listdir(temp), ["report.json"])
            self.assertEqual(path.read_text(), "third\n")

    def test_a_tree_past_a_bound_of_the_walk_is_refused(self):
        def refused(evidence, message):
            with self.assertRaises(gate.Refusal) as caught:
                gate.plain_tree(evidence, "lane evidence")
            self.assertIn(message, str(caught.exception))

        with tempfile.TemporaryDirectory(prefix="hit-gate-") as temp:
            d = Path(temp) / "nested" / "lane"
            d.mkdir(parents=True)
            (d / "receipt.json").write_text("{}")
            refused(str(Path(temp) / "missing"), "cannot be read")
            (Path(temp) / "linked").symlink_to(d)
            refused(str(Path(temp) / "linked"), "is a symbolic link or no directory")
            with (d / "big").open("wb") as big:
                big.truncate(gate.READ_LIMIT + 1)
            refused(str(d), f"holds 'big', which exceeds {gate.READ_LIMIT} bytes")
            (d / "big").unlink()
            deep = d / "deep"
            for _ in range(gate.TREE_DEPTH + 1):
                deep = deep / "d"
            deep.mkdir(parents=True)
            refused(str(d), f"deeper than {gate.TREE_DEPTH} levels")
            try:
                shutil.rmtree(d / "deep")
            except OSError as error:
                self.fail(f"the deep fixture cannot be removed: {error}")
            (d / "extra").write_text("a second entry")
            with mock.patch.object(gate, "TREE_ENTRIES", 1):
                refused(str(d), "holds more than 1 entries")
            (d / "extra").unlink()
            wide = Path(self.temp.name if hasattr(self, "temp") else d.parent) / "wide"
            wide.mkdir()
            for index in range(50):
                (wide / f"f{index}").write_text("")
            listed, scandir = [], os.scandir

            class Counted:
                def __init__(self, path):
                    self.inner = scandir(path)

                def __enter__(self):
                    return self

                def __exit__(self, *exc):
                    self.inner.close()

                def __iter__(self):
                    for entry in self.inner:
                        listed.append(entry.name)
                        yield entry

            with mock.patch.object(gate, "TREE_ENTRIES", 3), mock.patch.object(gate.os, "scandir", Counted):
                with self.assertRaises(gate.Refusal):
                    gate.plain_tree(wide, "a wide tree")
            self.assertLessEqual(len(listed), 4, "plain_tree listed the whole directory before its entry budget")
            shutil.rmtree(wide)
            (d / "artifacts").mkdir()
            for name, make in (("run.txt", lambda path: path.symlink_to("/dev/zero")), ("run.txt", os.mkfifo),
                               ("artifacts/input", lambda path: path.symlink_to(d / "receipt.json"))):
                make(d / name)
                refused(str(d), f"holds {name!r}, a symbolic link or special file")
                (d / name).unlink()
            (d / "run.txt").symlink_to("/dev/zero")
            os.chmod(d, 0o100)
            try:
                refused(str(d), "cannot be listed" if os.geteuid() else "holds 'run.txt'")
            finally:
                os.chmod(d, 0o700)
            (d / "run.txt").unlink()


class Command(unittest.TestCase):
    def test_each_command_word_run_as_a_program_exits_2_with_the_launchers_command(self):
        for words in ((), ("check",), ("schedule",), ("judge",)):
            with self.subTest(words=words):
                run = subprocess.run([sys.executable, str(ROOT / "scripts/hit-gate.py"), *words],
                                     stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=60)
                self.assertEqual((run.returncode, run.stdout, run.stderr),
                                 (2, "", "hit-gate.py: the commands run as bash scripts/tool.sh hit-gate\n"))
        with self.subTest(standard_error="closed"):
            run = subprocess.run([sys.executable, str(ROOT / "scripts/hit-gate.py"), "check"],
                                 stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                 preexec_fn=lambda: os.close(2), timeout=60)
            self.assertEqual((run.returncode, run.stdout), (2, b""))

    def test_the_receipt_replaces_only_a_regular_file_at_the_output_path(self):
        with tempfile.TemporaryDirectory(prefix="hit-gate-") as temp:
            target, output = (Path(temp) / name for name in ("target", "receipt.json"))
            output.write_text("an earlier receipt\n")
            gate.write_receipt(str(output), "a receipt\n")
            self.assertEqual(output.read_text(), "a receipt\n")
            mask = os.umask(0)
            os.umask(mask)
            self.assertEqual(output.stat().st_mode & 0o777, 0o666 & ~mask)
            target.write_text("kept\n")
            output.unlink()
            output.symlink_to(target)
            with self.assertRaisesRegex(gate.Refusal, "not a regular file"):
                gate.write_receipt(str(output), "refused\n")
            self.assertEqual(target.read_text(), "kept\n")
            self.assertTrue(output.is_symlink())
            with self.assertRaises(FileNotFoundError):
                gate.write_receipt(str(Path(temp) / "no" / "r"), "refused\n")
            with self.assertRaisesRegex(gate.Refusal, r"holds a `\.\.` step"):
                gate.write_receipt(f"{temp}/no/../receipt.json", "refused\n")
            self.assertEqual(target.read_text(), "kept\n")
            self.assertTrue(output.is_symlink())

    def test_a_link_at_the_outputs_directory_is_refused_and_a_link_above_it_is_followed(self):
        with tempfile.TemporaryDirectory(prefix="hit-gate-") as temp:
            outside, link = Path(temp) / "outside", Path(temp) / "link"
            (outside / "sub").mkdir(parents=True)
            link.symlink_to(outside)
            for name in ("report.json", "sub/../report.json"):
                with self.subTest(name=name), self.assertRaises(gate.Refusal):
                    gate.write_receipt(f"{link}/{name}", "refused\n")
                self.assertEqual([entry.name for entry in outside.iterdir()], ["sub"])
                self.assertEqual(list((outside / "sub").iterdir()), [])
            gate.write_receipt(link / "sub" / "report.json", "written\n")
            self.assertEqual((outside / "sub" / "report.json").read_text(), "written\n")
            self.assertEqual([entry.name for entry in (outside / "sub").iterdir()], ["report.json"])


if __name__ == "__main__":
    unittest.main()
