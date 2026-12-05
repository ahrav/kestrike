The cases of the readiness self-test stand in files by subject under
`scripts/readiness_tests/`, and `scripts/test-readiness.py` stays as the
one command that runs them: it names each case file in `PARTS`, imports
it and hands its cases to unittest. `support.py` in that directory holds
every fixture and helper the files share and no case, and each case file
takes its names with one star import, so a case reads what it read in
the one file and moves between files with no change to its text. A test
class keeps its name; `Runbooks` stands in four files over one base
class. Two cases of the runner hold the set: no file of the self-test
holds more than half of the bytes `scripts/readiness.py` reads of a
source, and every `.py` file of the directory but `__init__.py` and
`support.py` gives the run a case. This corrects one clause of
`docs/decisions/2026-12-04-1919-the-read-ahead-of-a-bind-is-one-script.md`:
the cases of the bind read stand in
`scripts/readiness_tests/runbook_bind_wave.py`, and the command that
runs them is the one that entry names. Reason: the one file had passed
the bytes the check reads of a source, so a case that named it as a
source could only fail, and every change of a runbook step added cases
to it, so two changes that each stood under the bound passed it
together and met in the file as text. A runner under the old name keeps
every caller's command, where files a workflow had to name would have
waited on a workflow change. A directory whose name ends in `_tests`
reads as test code to the check, and its files import each other by
name, which files named `test-readiness-<subject>.py` cannot. Half of
the bound leaves a file that fails the size case room to be cut before
any source rule can refuse it. The debt it leaves: the short selection by
class name, as `Runbooks.test_...`, no longer resolves, since the
runner's namespace holds no case class and four files hold a class of
that name, and a case is selected with `-k` or by its full name; the
star import hides from a reader of one case file where a name comes
from, and the repository runs no linter over its Python that would
check it. `docs/runbooks/failover/RB-bind-volume.md` and one row of
`verification/obligations.json` name `scripts/test-readiness.py` for
cases it runs, and both stay as they read: the runner's name is the one
that stays, and the files beneath it are cut again when one grows.
