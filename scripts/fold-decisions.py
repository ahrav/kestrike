#!/usr/bin/env python3
"""Fold the decision entry files into `docs/DECISIONS.md`, and hold a tree or a head to the fold.

Usage:
  fold-decisions.py --write
  fold-decisions.py --landing
  fold-decisions.py --check
  fold-decisions.py --joined
  fold-decisions.py --base BASE [--head TIP]

A decision is one file, `docs/decisions/YYYY-MM-DD-HHMM-<slug>.md`: the UTC time of the decision, then a slug of
lower-case letters, digits and single hyphens. The file holds the entry's text and no time: the decision, then
`Reason:` and the reason, as one paragraph of UTF-8 lines with a newline at its end and no blank line.
`docs/DECISIONS.md` is the record. Its standing text is
what stood in it ahead of the first fold, and the fold keeps that text byte for byte. Behind it the fold writes
one bullet for each entry file, in the order of the file names, which is the order of their times and, within
one minute, of their slugs by code point. A bullet is `- YYYY-MM-DD HH:MM. ` and the file's first line, then each
further line behind two spaces. The record's last line is the fold line, an HTML comment that counts the lines
of the standing text and gives their SHA-256. A record with no fold line is standing text whole.

`--write` reads the work tree that holds the current directory and writes the record where the fold differs from
it. A tree with no entry file keeps its record's bytes. `--check` reads the same tree and writes nothing. It
passes a record that is the fold of the entry files, or of a part of them: it names each file that no bullet
gives yet, since a head brings its entry files and a landing folds them. Both refuse, each with one line
`refuses PLACE: REASON` on stdout:

- a name under `docs/decisions/` of another form, or whose digits are no time of the calendar;
- an entry that is no regular file, an entry directory or a record that is none, and entry files with no record;
- an entry text that is no UTF-8, is empty or ends with no newline, or holds a blank line;
- an entry text whose first line opens with a time, `YYYY-MM-DD HH:MM`, behind a bullet's `-` or none: the fold
  writes the time from the name;
- an entry text that holds no `Reason:` as a word of its own, no decision ahead of the first one or no reason
  behind it;
- a record that is empty or ends with no newline;
- a line that opens `<!-- fold:` with text behind it, which a hand wrote;
- a fold line that is not the one the fold writes over the lines it counts: the standing text changed, or the
  line did;
- a bullet behind the standing text that no entry file gives at that place: the file changed after its fold, or
  a hand wrote, moved or repeated the bullet;
- a record with no fold line that holds an entry file's bullet: a hand wrote the entry into the record or removed
  the fold line, and a fold would write the entry a second time.

A run that refuses an entry file reads the record no further. A refusing run ends with one line on stderr that
counts the refusals and names the place of the first. A tree with neither a record nor an entry file passes.

`--landing` is what a landing runs on each of its merges: `--write`, but for a merge that takes the main branch
into a head. That is the merge that stands in the work tree, or else the merge commit at `HEAD`, where the commit
it merges in is one `origin/main` holds. A head leaves the record to its landing, so there `--landing` writes
nothing and says so. A `HEAD` that is no merge, and every merge in a clone with no `origin/main`, is folded as
`--write` folds it.

`--base BASE --head TIP` reads commits through Git and never the work tree; TIP defaults to `HEAD`. BASE names a
commit of the main branch, such as `origin/main`, and the head is held against the merge base of BASE and TIP,
the commit it left the main branch at: what the main branch gained since is no change of the head's. The check
holds a head to what it may bring: every file that the merge base holds under `docs/decisions/` stands in TIP
with the same mode and bytes, the record is the same blob in both, and TIP's tree passes `--check`. A head
therefore adds entry files and leaves the record as the main branch held it. A correction or a withdrawal of a
landed entry is a new entry file, and a head that reverts a landed change keeps the entry file that change
brought.

`--joined` reads the commit at `HEAD` through Git and never the work tree, and holds it as the gate of a landing
finds it. The commit's tree passes what `--check` passes. Where the commit is a landing's merge, the record also
gives every entry file its bullet: a landing commits the fold with each of its merges, so no file waits behind
one, and a file that does is refused by name. A landing's merge is a merge commit that stands on the main
branch: a commit of two parents or more whose first parent is a commit of `origin/main`'s first-parent line,
the commits that `origin/main` named one after the other, or a merge commit whose first parents reach that line
through merge commits alone, as the merges of one landing stack. What either side changed plays no part: the
merge of a head that already held the main branch's tip, which changes no path against the head, is a landing's
merge and is refused for a file that waits. The merge that `origin/main` itself names is one too, so a run on
the main branch's tip holds a landing's merge commit as the gate did. Every other commit is held as a head,
whose entry files wait for their landing: a commit of one parent or none, and a merge commit that stands on a
head's own commit, which takes the main branch or another head into that head. A merge commit in a clone with
no `origin/main` is held as a landing's merge. A pull request's test merge has the shape of a landing's merge
and waits with reason, so it is held with `--base` and never with `--joined`. So has a head that merges another
head with `--no-ff` while it stands on a commit of the main branch's line: it is held as a landing's merge
until the head holds a commit of its own ahead of the merge.

The rule reads `origin/main`'s first-parent line as the main branch, which it is while each landing makes a
merge commit: a landing merges with `--no-ff`. A landing that moves the main branch forward to a head's tip
makes no commit and puts the head's own commits on that line, and the parents of a head's merge of the main
branch mirror those of a landing's merge, so Git cannot tell the two apart there. A tip of one parent passes
with its files named. A tip that is the head's merge of the main branch passed the gate as a head's merge, and
once `origin/main` names it, it is held as a landing's merge and refused for each file that waits: `--landing`
writes nothing at it, and the fold of the next landing writes the files. A landing's merge on top of such a tip
is held as a head's merge, and passes with files waiting, until `origin/main` names the tip.

Exit 0 passes, 1 refuses, 2 gives no verdict: a Git failure, a BASE, a TIP or a `HEAD` that names no commit, or
a BASE and a TIP that share no history.
"""

import argparse
import datetime
import hashlib
import io
import os
import re
import stat
import subprocess
import sys
from pathlib import Path

RECORD = "docs/DECISIONS.md"
ENTRIES = "docs/decisions"
NAME = re.compile(r"(\d{4}-\d{2}-\d{2})-(\d{2})(\d{2})-[a-z0-9]+(?:-[a-z0-9]+)*\.md")
NAMED = ("an entry file is named YYYY-MM-DD-HHMM-<slug>.md, by the UTC time of its decision and a slug of "
         "lower-case letters, digits and single hyphens")
# The time a bullet opens with, behind the bullet's mark or none. An entry text that opens with one would stand in
# the record with two.
TIMED = re.compile(r"\s*(?:-\s*)?\d{4}-\d{2}-\d{2} \d{2}:\d{2}")
# The mark between an entry's decision and its reason: a word of its own, so that `NoReason:` holds none.
REASON = "Reason:"
MARK = re.compile(rf"(?<!\S){REASON}(?!\S)")
# A line of the record that opens with these bytes is a fold line, whatever follows them.
FOLD_OPENS = b"<!-- fold:"
FOLD_COUNT = re.compile(rb"<!-- fold: lines 1 to (\d+) ")
UPSTREAM = "refs/remotes/origin/main"
FOLD_LINE = ("<!-- fold: lines 1 to {count} stand as written (SHA-256 {digest}). scripts/fold-decisions.py writes "
             "every line after them from the files under docs/decisions/: add an entry as a file there and leave "
             "this file as it is. -->\n")
HINT = "docs/agents/ci.md states the rule under \"The decision record\""
# What a head is told beside a refusal of its own change.
HEAD_ADDS = ("a head adds its entry as a file docs/decisions/YYYY-MM-DD-HHMM-<slug>.md and leaves the record as "
             "main holds it")
LANDED = ("a landed entry file stays as it landed, also where a head reverts the change that brought it; a correction "
          "or a withdrawal is a new entry file that names the entry")
# What a refusal of `--joined` says beside the file that waits.
UNFOLDED = ("a landing runs `scripts/fold-decisions.py --landing` on each of its merges and commits the record with "
            "the merge, a head merges another head on top of a commit of its own, and where the main branch moved "
            "forward to a head's merge with no merge commit of a landing, the fold of the next landing writes the file")

class Unjudged(Exception):
    """The program cannot give a verdict; the message says why."""


class Refused(Exception):
    """An entry file the fold refuses; the message is the reason."""


def git(*args):
    """Return the stdout bytes of `git args`, reading the original objects whatever `refs/replace/` holds."""
    result = subprocess.run(("git", "--no-replace-objects", *args), capture_output=True)
    if result.returncode != 0:
        raise Unjudged(f"git {' '.join(args)}: {result.stderr.decode(errors='replace').strip()}")
    return result.stdout


def named(name):
    """Return the commit that name gives, or None where it names none."""
    found = subprocess.run(("git", "--no-replace-objects", "rev-parse", "-q", "--verify", f"{name}^{{commit}}"),
                           capture_output=True)
    return found.stdout.decode().strip() if found.returncode == 0 else None


def main_holds(commit):
    """Say whether `origin/main` holds commit. A clone with no `origin/main` holds none."""
    return subprocess.run(("git", "--no-replace-objects", "merge-base", "--is-ancestor", commit, UPSTREAM),
                          capture_output=True).returncode == 0


def taken_from_main():
    """Return the commit that the merge at `HEAD` merges in, where `origin/main` holds that commit, and else None.

    The merge is the one that stands in the work tree, or else the merge commit at `HEAD`. One that merges a
    commit of the main branch takes that branch into a head.
    """
    for name in ("MERGE_HEAD", "HEAD^2"):
        commit = named(name)
        if commit:
            return commit if main_holds(commit) else None
    return None


class WorkTree:
    """The record and the entry directory of the work tree at root. A link is read as a link, never followed."""

    def __init__(self, root):
        self.root = Path(root)

    def kind(self, path):
        """Return `file`, `directory` or `absent` for path, and `other` for a link and every further kind."""
        try:
            mode = os.lstat(self.root / path).st_mode
        except (FileNotFoundError, NotADirectoryError):
            return "absent"
        return "file" if stat.S_ISREG(mode) else "directory" if stat.S_ISDIR(mode) else "other"

    def names(self):
        """Return the names in the entry directory, in the order the fold writes them."""
        return sorted(os.listdir(self.root / ENTRIES)) if self.kind(ENTRIES) == "directory" else []

    def read(self, path):
        return (self.root / path).read_bytes()


class CommitTree:
    """The record and the entry directory in the tree of one commit, read through Git."""

    def __init__(self, commit):
        self.held = {**self.listed(commit, RECORD), **self.listed(commit, ENTRIES)}
        if self.kind(ENTRIES) == "directory":
            self.held.update(self.listed(commit, f"{ENTRIES}/"))

    @staticmethod
    def listed(commit, path):
        """Return {path: (mode, type, object ID)} for what `git ls-tree` prints for path in the tree of commit."""
        found = {}
        for entry in git("ls-tree", "-z", "--full-tree", commit, "--", path).split(b"\0"):
            if entry:
                held, _, name = entry.partition(b"\t")
                found[name.decode(errors="surrogateescape")] = tuple(held.decode().split())
        return found

    def ident(self, path):
        """Return the mode, type and object ID of path, or None where the tree holds none."""
        return self.held.get(path)

    def kind(self, path):
        """Return `file`, `directory` or `absent` for path, and `other` for a link and a submodule."""
        mode, form, _ = self.held.get(path, ("", "absent", ""))
        return "file" if form == "blob" and mode.startswith("100") else "directory" if form == "tree" else (
            "absent" if form == "absent" else "other")

    def names(self):
        """Return the names in the entry directory, in the order the fold writes them."""
        return sorted(path[len(ENTRIES) + 1:] for path in self.held if path.startswith(f"{ENTRIES}/"))

    def read(self, path):
        return git("cat-file", "blob", self.held[path][2])


def bullet(name, kind, read):
    """Return the bytes the fold writes for the entry file name of that kind, whose bytes read() returns.

    Raises Refused with the reason for a file the fold takes no entry from.
    """
    found = NAME.fullmatch(name)
    if not found:
        raise Refused(NAMED)
    day, hour, minute = found.groups()
    try:
        datetime.datetime.strptime(f"{day} {hour}:{minute}", "%Y-%m-%d %H:%M")
    except ValueError:
        raise Refused("the digits of the name are no time of the calendar") from None
    if kind != "file":
        raise Refused("an entry is a regular file, and this is none")
    try:
        text = read().decode("utf-8")
    except UnicodeDecodeError:
        raise Refused("the text is no UTF-8") from None
    if not text.endswith("\n"):
        raise Refused("the text is empty or ends with no newline")
    lines = text[:-1].split("\n")
    blank = [at for at, line in enumerate(lines, 1) if not line.strip()]
    if blank:
        raise Refused(f"line {blank[0]} is blank, and an entry is one paragraph")
    if TIMED.match(lines[0]):
        raise Refused("line 1 opens with a time, and the fold writes the time of the file's name")
    whole = " ".join(lines)
    mark = MARK.search(whole)
    if not mark:
        raise Refused(f"the text holds no `{REASON}` as a word of its own, and an entry is the decision, then "
                      f"`{REASON}` and the reason")
    if not whole[:mark.start()].strip():
        raise Refused(f"no decision stands ahead of `{REASON}`")
    if not whole[mark.end():].strip():
        raise Refused(f"no reason stands behind `{REASON}`")
    return (f"- {day} {hour}:{minute}. {lines[0]}\n" + "".join(f"  {line}\n" for line in lines[1:])).encode()


def fold_line(standing):
    """Return the fold line over the lines of the standing text."""
    return FOLD_LINE.format(count=len(standing), digest=hashlib.sha256(b"".join(standing)).hexdigest()).encode()


class Judged:
    """What a tree holds, as the fold reads it.

    `findings` lists each refusal as (place, reason); with one or more of them the further fields say nothing.
    `text` is the record's bytes, or None for a tree with no record. `standing` is the lines of its standing
    text, `bullets` is (name, bytes) for each entry file in the order the fold writes them, and `folded` names
    the entry files whose bullets the record holds.
    """

    def __init__(self, findings=(), text=None, standing=(), bullets=(), folded=()):
        self.findings, self.text, self.standing = list(findings), text, list(standing)
        self.bullets, self.folded = list(bullets), list(folded)


def judged(tree):
    """Read the record and the entry files of tree and return them as a Judged."""
    if tree.kind(ENTRIES) not in ("directory", "absent"):
        return Judged([(ENTRIES, "the entry files stand in a directory of the tree, and this is none")])
    findings, bullets = [], []
    for name in tree.names():
        path = f"{ENTRIES}/{name}"
        try:
            bullets.append((name, bullet(name, tree.kind(path), lambda path=path: tree.read(path))))
        except Refused as reason:
            findings.append((path, str(reason)))
    if findings:
        return Judged(findings)
    if tree.kind(RECORD) == "absent":
        return Judged([(RECORD, "the tree holds entry files and no record")] if bullets else ())
    if tree.kind(RECORD) != "file":
        return Judged([(RECORD, "the record is a regular file, and this is none")])
    text = tree.read(RECORD)
    if not text.endswith(b"\n"):
        return Judged([(RECORD, "the record is empty or ends with no newline")])
    lines = [line + b"\n" for line in text[:-1].split(b"\n")]
    last = len(lines) - 1
    marks = [at for at, line in enumerate(lines) if line.startswith(FOLD_OPENS)]
    if marks and marks[0] != last:
        return Judged([(f"{RECORD}:{marks[0] + 2}", f"text stands behind the fold line of line {marks[0] + 1}: the "
                        f"fold alone writes the record, and an entry is a file under {ENTRIES}/")])
    if not marks:
        for name, written in bullets:
            if b"\n" + written in b"\n" + text:
                return Judged([(RECORD, f"the record holds the bullet of {ENTRIES}/{name} and no fold line: a hand "
                                "wrote the entry into the record or removed the fold line")])
        return Judged(text=text, standing=lines, bullets=bullets)
    # A fold line with no count is held to the count of every line above it, which it cannot state.
    count = FOLD_COUNT.match(lines[last])
    standing = lines[:int(count.group(1)) if count else last]
    if lines[last] != fold_line(standing):
        return Judged([(f"{RECORD}:{last + 1}", "the fold line is not the one the fold writes over the lines it "
                        "counts: the standing text or the fold line was changed by hand")])
    # A line behind two spaces belongs to the bullet above it; every other line opens one.
    opened = []
    for at, line in enumerate(lines[len(standing):last], len(standing) + 1):
        if line.startswith(b"  ") and opened:
            opened[-1][1] += line
        else:
            opened.append([at, line])
    folded, place = [], 0
    for at, written in opened:
        match = next((index for index in range(place, len(bullets)) if bullets[index][1] == written), None)
        if match is None:
            first = written.split(b"\n")[0].decode(errors="replace")[:80]
            return Judged([(f"{RECORD}:{at}", f"no entry file gives the entry that opens here at this place, "
                            f"`{first}`: an entry file changed after its landing, or the entry was written, moved "
                            "or repeated by hand")])
        folded.append(bullets[match][0])
        place = match + 1
    return Judged(text=text, standing=standing, bullets=bullets, folded=folded)


def head_findings(old, new):
    """Return what the tree new, a head's, changes that a head may not; old is the tree it left the main branch at."""
    findings = []
    for name in old.names():
        path = f"{ENTRIES}/{name}"
        if new.ident(path) is None:
            findings.append((path, f"the file left the tree after its landing; {LANDED}"))
        elif new.ident(path) != old.ident(path):
            findings.append((path, f"the file changed after its landing; {LANDED}"))
    if new.ident(RECORD) != old.ident(RECORD):
        before, after = (tree.read(RECORD).split(b"\n") if tree.kind(RECORD) == "file" else [] for tree in (old, new))
        differ = [at for at in range(max(len(before), len(after))) if before[at:at + 1] != after[at:at + 1]]
        change = ("the head removes the record" if new.ident(RECORD) is None else
                  f"the head changes the record at line {differ[0] + 1}" if differ else
                  "the head changes the record's mode")
        findings.append((RECORD, f"{change}; {HEAD_ADDS}"))
    return findings


def counted(count, one, many):
    return f"{count} {one if count == 1 else many}"


def commit_of(name):
    return git("rev-parse", "--verify", "--end-of-options", f"{name}^{{commit}}").decode().strip()


def waiting(found):
    """Return the path of each entry file of found that its record gives no bullet."""
    return [f"{ENTRIES}/{name}" for name, _ in found.bullets if name not in found.folded]


def stands(found):
    """Return what a passing run says of the tree that found holds; found has no finding."""
    if found.text is None:
        return "the tree holds no record and no entry file"
    waits = waiting(found)
    return (f"the record is the fold of the tree's {counted(len(found.bullets), 'entry file', 'entry files')}"
            + (f" but for {', '.join(waits)}, which the fold of a landing adds" if waits else ""))


def main_line():
    """Return the commits of `origin/main`'s first-parent line, or None in a clone with no `origin/main`.

    The line holds each commit that `origin/main` named: the commit it names, that commit's first parent and so on.
    """
    found = subprocess.run(("git", "--no-replace-objects", "rev-list", "--first-parent", UPSTREAM),
                           capture_output=True)
    return set(found.stdout.decode().split()) if found.returncode == 0 else None


def stands_on(tip):
    """Return how the merge tip stands, as (whether it is a landing's merge, the words for where it stands).

    tip is a merge commit. It is a landing's merge where its first parent is a commit of `origin/main`'s
    first-parent line or a merge commit whose first parents reach that line through merge commits alone, and in
    a clone with no `origin/main`. A commit of one parent or none off that line ends the walk: a head made it,
    and the merge is the head's.
    """
    main = main_line()
    if main is None:
        return True, "in a clone with no origin/main"
    # Each row is a commit and its parents, from tip's first parent back along the first parents.
    walk = git("rev-list", "--first-parent", "--parents", f"{tip}^1").decode().splitlines()
    for at, (commit, *above) in enumerate(row.split() for row in walk):
        if commit in main:
            return True, ("a commit of origin/main's first-parent line" if at == 0 else
                          "a merge commit whose first parents reach origin/main's first-parent line through merge "
                          "commits alone")
        if len(above) < 2:
            break
    return False, ("a commit that neither stands on origin/main's first-parent line nor reaches it through merge "
                   "commits alone")


def joined():
    """Hold the commit at `HEAD` as `--joined` does; return (findings, the line a passing run prints)."""
    tip, first, side = commit_of("HEAD"), named("HEAD^1"), named("HEAD^2")
    lands = False
    if side is None:
        held = f"{tip[:12]} is no merge commit, so its entry files may wait for a landing"
    else:
        lands, where = stands_on(tip)
        held = f"{tip[:12]} merges {side[:12]} into {first[:12]}, {where}, so it is held as " + (
            "a landing's merge" if lands else "a head's merge and its entry files may wait for a landing")
    found = judged(CommitTree(tip))
    if found.findings:
        return found.findings, held
    return [(path, f"the record gives this file no bullet, and {held}; {UNFOLDED}")
            for path in (waiting(found) if lands else ())], f"{held}: {stands(found)}"


def verdict(args):
    """Run the mode args names; return (findings, the line a passing run prints)."""
    if args.base:
        tip = commit_of(args.head or "HEAD")
        left = git("merge-base", commit_of(args.base), tip).decode().strip()
        old, new = CommitTree(left), CommitTree(tip)
        findings = head_findings(old, new) + judged(new).findings
        added = counted(len(new.names()) - len(old.names()), "entry file", "entry files")
        return findings, f"{tip[:12]} adds {added} to the {len(old.names())} of its base and leaves the record as it is"
    if args.joined:
        return joined()
    root = Path(git("rev-parse", "--show-toplevel").decode().rstrip("\n"))
    taken = taken_from_main() if args.landing else None
    if taken:
        return [], (f"the merge takes {taken[:12]} of the main branch into a head, and a head leaves the record to "
                    "its landing: nothing is written")
    found = judged(WorkTree(root))
    held = counted(len(found.bullets), "entry file", "entry files")
    if found.findings or found.text is None:
        return found.findings, stands(found)
    if args.check:
        return [], stands(found)
    text = found.text if not found.bullets else (
        b"".join(found.standing) + b"".join(written for _, written in found.bullets) + fold_line(found.standing))
    if text == found.text:
        return [], f"the fold leaves {RECORD} as it stands, with {held}"
    (root / RECORD).write_bytes(text)
    new = len(found.bullets) - len(found.folded)
    return [], f"wrote {RECORD} with {counted(len(found.bullets), 'entry', 'entries')}, {new} of them new"


def main(argv):
    parser = argparse.ArgumentParser(description="Fold the decision entry files into the record, or hold a tree "
                                                 "or a head to the fold.")
    parser.add_argument("--write", action="store_true", help="write the record of the work tree from its entry files")
    parser.add_argument("--landing", action="store_true",
                        help="write as --write, but for a merge that takes the main branch into a head")
    parser.add_argument("--check", action="store_true", help="judge the work tree and write nothing")
    parser.add_argument("--joined", action="store_true",
                        help="judge the commit at HEAD, and as a landing's merge where it is a merge commit that "
                             "stands on origin/main's first-parent line")
    parser.add_argument("--base", help="judge the commit of --head as a head that left the main branch, of which "
                                       "BASE is a commit, at the merge base of the two")
    parser.add_argument("--head", help="the head's commit, HEAD where it is left out")
    args = parser.parse_args(argv)
    if ((args.write, args.landing, args.check, args.joined, bool(args.base)).count(True) != 1
            or (args.head and not args.base)):
        parser.error("name one of --write, --landing, --check, --joined and --base BASE; --head goes with --base")
    try:
        findings, passed = verdict(args)
    except Unjudged as error:
        print(f"fold-decisions: {error}", file=sys.stderr)
        return 2
    # A character the output encoding lacks prints escaped, so the exit code depends on the findings only.
    stdout = io.TextIOWrapper(sys.stdout.buffer, encoding=sys.stdout.encoding, errors="backslashreplace",
                              write_through=True)
    stdout.write("".join(f"refuses {place}: {reason}\n" for place, reason in findings) if findings
                 else f"fold-decisions: {passed}\n")
    stdout.detach()
    if findings:
        print(f"fold-decisions: {len(findings)} refused, the first at {findings[0][0]}; {HINT}", file=sys.stderr)
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
