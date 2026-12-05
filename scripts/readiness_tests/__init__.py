"""The cases of the readiness self-test, which `scripts/test-readiness.py` runs.

`support.py` holds the fixtures and helpers the case files share, and no case. Every other file holds the
cases of one subject and opens with `from readiness_tests.support import *`, so a case reads the shared
names where it stands and moves to another file with no change to its text. The runner names each case
file; its own cases refuse a `.py` file of this directory that gives the run no case, and a file of the
self-test that holds more than half of the bytes `scripts/readiness.py` reads of a source."""
