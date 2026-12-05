#!/usr/bin/env python3
"""Write or check the lists of the files that the Kani harnesses and the Loom models prove.

Usage:
  subject-lists.py write
  subject-lists.py check

`verification/artifact-maps.json` gives an entry of `maps` the key `listed_in`, one path, where the map's
reader takes the files that the entry's artifacts prove from a list of the repository: the `Kani harness`
entry names `verification/kani/subjects.json` and the `Loom model` entry `verification/loom/subjects.json`.
This program makes each such list from the map and the tracked files of the checkout it stands in, so a list
is never written by hand, and `check` refuses a list that differs from what `write` gives.

A list is one JSON object. Each key is the path of a file that the entry matches, written from the top of the
checkout, and its value is the sorted array of the paths of its subjects. The reader takes each string of the
object whole and counts one that holds a `/`, so a file at the top is written `./name`, and the object holds
no other string. Two entries that name one path share that list. An entry matches the tracked files that one
of its `files` patterns matches, a git `glob` pathspec, and that have a line its `holds` fits, a POSIX
extended regular expression, as `git grep -l -E` lists them.

The subjects of a file are the module files that its imports resolve to:

- The file is read under the `src/` directory nearest its name; a file under none has no subject. A file
  with an inline `mod verification { .. }` block is read from that block alone. A file named `*_kani.rs`,
  and a file with no such block, is read whole. The block is the first module of that very name: a module
  `verification_helpers`, and the words in a comment or a literal, are no block. It ends at the brace that
  closes it: a brace in a comment, a string, a raw string or a character literal is not counted. A block
  comment is taken to end at its first `*/`.
- Each `use` declaration gives the full paths of its tree (`a::{b, c::d as e}` gives `a::b` and `a::c::d`),
  and each qualified path that starts with `crate::` or `super::` counts wherever it stands, in a signature,
  a body or a comment. A declaration is read from the word `use` to the next `;`, wherever the word stands,
  and also from the start of a line that opens with `use` or `pub use`, so the word in a comment above a
  declaration hides none of the declaration's paths.
- `crate::x` is the module `x` of the crate. A run of `super` in the block is counted from the block, whose
  parent is the file's module. In a file read whole it is counted both from the file's module and from a
  module inside the file, since such a file imports at its top and inside its harness module.
- `src/lib.rs` and `src/main.rs` are counted as a module `lib` or `main` one below the crate's root, as the
  map's reader counted them: one `super` from a module inside such a file read whole, and two from a module
  two deep or from its block, name a module of the root. Such a file is the crate's root module as well, so
  one `super` in its block names a module of the root too.
- A module path resolves to the file of its longest prefix that is a module of the crate, `a/b.rs` or
  `a/b/mod.rs`, and a segment written as a raw identifier, `r#type`, is the module `type`. Where one name
  is left behind a prefix of two or more segments, the name is an item that the module may export from a
  file below it, so each Rust file under `a/b/` is a subject too.
- The file itself is no subject of its own, and neither is a test module: a file whose module path has a
  segment that ends in `_tests`, or ends in the segment `tests` below another.

The rule reads text, not syntax: a path in a comment counts, a path that a macro builds does not, and a name
brought in by a glob import resolves to the module that the glob names. `check` therefore holds a list to
this rule and to nothing more.

`scripts/test-agent-hooks.py`, which the `comment-policy` job runs on every pull request, calls `faults` on
its checkout, so a change fails there until `write` has run and the list is committed where it adds, removes
or renames a harness or a model, changes what one imports, or adds, removes or renames a Rust file under a
crate's `src/` that an import resolves to or that lies below a module whose item is imported. The last kind
touches no harness and no model: a new file below `a/b/` enters the row of each file that imports an item of
the module `a::b`.

Both forms read the files that Git tracks: the index names them, and `git grep` searches them as the checkout
holds them. A file that is new, removed or renamed and not yet staged (`git add`, `git rm`, `git mv`) is
therefore read as the index has it, so stage such a change before `write`; the list is otherwise the one of
the tree before the change, and the job refuses it.

Exit 0: `write` wrote each list, or `check` found each list as `write` gives it. Exit 1: `check` prints one
line for each list that differs. Exit 2: a call with other arguments, a map that cannot be read, an entry
whose `listed_in` is not one path below the top of the checkout without a glob character, is a symbolic link
or resolves to a place outside the checkout, or a failed git command.
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MAP = "verification/artifact-maps.json"
WRITE = "python3 scripts/subject-lists.py write"
# A `use` declaration up to its semicolon, and a qualified path from the crate's root or a parent module.
# `USE` takes the word wherever it stands, so the word in a comment runs on through the next declaration, and
# `DECLARED` takes a declaration from the start of its line, which that run would hide.
USE = re.compile(r"\buse\s+([^;]+);")
DECLARED = re.compile(r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?[ \t]+)?use\s+([^;]+);")
QUALIFIED = re.compile(r"\b((?:crate|super)(?:::(?:r#)?[A-Za-z_0-9]+)+)")
GLOB = re.compile(r"[*?\[]")
# A comment, a raw string, a string or a character literal: text whose braces open and close no block.
QUIET = re.compile(r"""//[^\n]*|/\*.*?\*/|r(#*)".*?"\1|"(?:\\.|[^"\\])*"|'(?:\\.[^']*|[^'\\])'""", re.S)
# The declaration of the module `verification`, or text of `QUIET`, in which the words declare no module.
DECLARED_BLOCK = re.compile(QUIET.pattern + r"|\b(mod verification)\b", re.S)


class Refused(Exception):
    """A map or a checkout that the program cannot read. Its text is the line printed ahead of exit 2."""


def git(root, *args):
    """Return the NUL-separated names that one git command lists in the checkout at root."""
    env = {name: value for name, value in os.environ.items() if not name.startswith("GIT_")}
    done = subprocess.run(("git", "-C", str(root), *args), capture_output=True, env=env)
    # `git grep` exits 1 where no file fits.
    if done.returncode not in (0, 1):
        raise Refused(f"git {args[0]}: {done.stderr.decode(errors='replace').strip()}")
    return {name for name in done.stdout.decode(errors="surrogateescape").split("\0") if name}


def use_paths(tree):
    """Return each full path of one `use` tree, an alias dropped: `a::{b, c::{d, e as f}}` gives `a::b`,
    `a::c::d` and `a::c::e`."""
    head, brace, rest = tree.strip().partition("{")
    if not brace:
        return [head.split(" as ")[0].strip()]
    parts, depth, start = [], 1, 0
    for at, char in enumerate(rest):
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                parts.append(rest[start:at])
                break
        elif char == "," and depth == 1:
            parts.append(rest[start:at])
            start = at + 1
    return [full for part in parts if part.strip() for full in use_paths(head + part.strip())]


def verification_block(text):
    """Return the text of the inline `mod verification { .. }` block of a file, by a count of the braces that
    stand outside a comment, a string and a character literal, or the empty text where the file has none or
    declares the module in a file of its own. The block is the first module of that very name whose
    declaration stands outside a comment, a string and a character literal."""
    start = next((found.start(2) for found in DECLARED_BLOCK.finditer(text) if found.group(2)), -1)
    rest = text[max(start, 0):]
    before, brace, _ = rest.partition("{")
    if start < 0 or not brace or ";" in before:
        return ""
    depth, at = 0, len(before)
    while at < len(rest):
        quiet = QUIET.match(rest, at)
        if quiet:
            at = quiet.end()
            continue
        depth += (rest[at] == "{") - (rest[at] == "}")
        at += 1
        if depth == 0:
            return rest[:at]
    return rest


def module(source, path):
    """Return the module path, as a list of segments, of the Rust file at path under the directory source,
    which ends in `src/`."""
    inner = path[len(source):-len(".rs")]
    return (inner[:-len("/mod")] if inner.endswith("/mod") else inner).split("/")


def test_module(segments):
    """Whether a module path is a test module's: a segment ends in `_tests`, or the last is `tests` below another."""
    return any(segment.endswith("_tests") for segment in segments) or (segments[-1] == "tests" and len(segments) > 1)


def subjects(tree, path, text):
    """Return the files of the set tree that the file at path, with the content text, names by its imports,
    as the header states the rule."""
    at = ("/" + path).rfind("/src/")
    if at < 0 or not path.endswith(".rs"):
        return set()
    source = path[:at + len("src/")]
    block = "" if path.endswith("_kani.rs") else verification_block(text)
    # A root file keeps the reader's count from a module `lib` or `main`, which names the root's modules from
    # a module one or two deep in the file. It is the crate's root module as well, so a `super` is counted
    # from the root too: that adds a path for one `super` of its block and none for a file read whole.
    homes = [module(source, path)] + ([[]] if path[len(source):] in ("lib.rs", "main.rs") else [])
    text = block or text
    named = [full for use in {*USE.findall(text), *DECLARED.findall(text)}
             for full in use_paths(" ".join(use.split()))]
    named += QUALIFIED.findall(text)
    found = set()
    for full in named:
        # A raw identifier names the module without its mark: `r#type` is the module `type`, in `type.rs`.
        segments = [segment.strip()[2 * segment.strip().startswith("r#"):] for segment in full.split("::")]
        supers = next((at for at, segment in enumerate(segments) if segment != "super"), len(segments))
        if segments[0] == "crate":
            targets = [segments[1:]]
        else:
            # In the block one `super` is the file's module. A file read whole is tried both ways.
            ups = (supers - 1,) if block else (supers, supers - 1)
            targets = [home[:len(home) - up] + segments[supers:]
                       for home in homes for up in ups if supers and up <= len(home)]
        for target in targets:
            for count in range(len(target), 0, -1):
                stem = source + "/".join(target[:count])
                file = next((file for file in (stem + ".rs", stem + "/mod.rs") if file in tree), None)
                if file is None:
                    continue
                if file != path:
                    found.add(file)
                    if len(target) - count == 1 and count >= 2:
                        found.update(below for below in tree if below.startswith(stem + "/") and below.endswith(".rs"))
                break
    return {file for file in found - {path} if not test_module(module(source, file))}


def lists(root):
    """Return what `write` gives for the checkout at root: each list's path with its object, a file that an
    entry with `listed_in` matches to the sorted paths of its subjects."""
    try:
        entries = json.loads((Path(root) / MAP).read_text(encoding="utf-8"))["maps"]
        listed = [(entry["kind"], entry["files"], entry.get("holds", ""), entry["listed_in"])
                  for entry in entries if "listed_in" in entry]
    except (OSError, ValueError, KeyError, TypeError) as error:
        raise Refused(f"{MAP}: {error!r}; one object with a list `maps` of entries, each with a `kind` and a "
                      "list `files`, is required") from None
    tree, found = git(root, "ls-files", "-z"), {}
    for kind, files, holds, under in listed:
        if not (isinstance(under, list) and len(under) == 1 and isinstance(under[0], str)
                and not GLOB.search(under[0])):
            raise Refused(f"{MAP}: the `listed_in` of the entry {json.dumps(kind)} is {json.dumps(under)}; this "
                          "program writes one list an entry, at one path below the top of the checkout, without "
                          "a glob character")
        # `write` writes the list at this path, so the path is no link and its resolved place lies in the
        # checkout: a path from the host's root, one that a `..` leads out and one through a linked directory
        # are refused.
        place = Path(root) / under[0]
        if place.is_symlink() or Path(root).resolve() not in place.resolve().parents:
            raise Refused(f"{MAP}: the `listed_in` of the entry {json.dumps(kind)} is {json.dumps(under)}, which "
                          "is a symbolic link or leads out of the checkout; a list is a file of the checkout "
                          "itself")
        rows = found.setdefault(under[0], {})
        for path in sorted(git(root, "grep", "--no-color", "-z", "-l", "-E", "-e", holds, "--",
                               *(f":(glob){pattern}" for pattern in files))):
            text = (Path(root) / path).read_text(encoding="utf-8", errors="replace")
            rows[path if "/" in path else f"./{path}"] = sorted(subjects(tree, path, text))
    return found


def rendered(rows):
    """Return the text of one list: its object with sorted keys, one path a line."""
    return json.dumps(rows, indent=2, sort_keys=True, ensure_ascii=False) + "\n"


def difference(text, rows):
    """Return the first way in which the text of a list differs from the object rows, as words for a reader."""
    try:
        held = json.loads(text)
    except ValueError as error:
        return f"it is no JSON ({error})"
    if not isinstance(held, dict):
        return "it is no JSON object"
    for path in sorted(set(rows) | set(held)):
        if path not in held:
            return f"it lacks {path}, which its entry of the map matches"
        if path not in rows:
            return f"it holds {path}, which its entry of the map does not match"
        if held[path] != rows[path]:
            wrong = sorted({name if isinstance(name, str) else json.dumps(name) for name in held[path]}
                           ^ set(rows[path])) if isinstance(held[path], list) else []
            return (f"under {path} it and what `write` gives differ in {wrong[0]}" if wrong
                    else f"the value of {path} is no sorted array of its subjects")
    return "its text is not in the form that `write` gives"


def faults(root):
    """Return one line for each list of the checkout at root that is absent or differs from what `write`
    gives; an empty list passes."""
    found = []
    for path, rows in sorted(lists(root).items()):
        try:
            text = (Path(root) / path).read_text(encoding="utf-8")
        except (OSError, ValueError) as error:
            found.append(f"{path}: the list cannot be read ({getattr(error, 'strerror', None) or error}); "
                         f"run `{WRITE}` and commit the list")
            continue
        if text != rendered(rows):
            found.append(f"{path}: {difference(text, rows)}; run `{WRITE}` and commit the list")
    return found


def main(argv):
    if argv not in (["write"], ["check"]):
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    try:
        if argv == ["check"]:
            found = faults(ROOT)
            print("\n".join(found) if found else "subject-lists: each list is what `write` gives")
            return 1 if found else 0
        for path, rows in sorted(lists(ROOT).items()):
            (ROOT / path).parent.mkdir(parents=True, exist_ok=True)
            (ROOT / path).write_text(rendered(rows), encoding="utf-8")
            print(f"subject-lists: wrote {path}: {len(rows)} files, "
                  f"{len({name for names in rows.values() for name in names})} subjects")
    except Refused as fault:
        print(f"subject-lists: {fault}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
