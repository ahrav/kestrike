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

The subjects of a file are the module files that its imports resolve to. The file's text is read as code,
with each comment and each literal set aside: a line comment, a block comment with the block comments
nested in it, a string, a byte string, a C string, the raw form of each, and a character or a byte
literal. A brace, a comma, a semicolon and a word in one of them is no syntax.

The program holds no lexer and no reading of a `mod` item of its own. It loads `scripts/verify-receipts.py`,
which stands beside it, and with it the lexer that the script loads, `scripts/judge-rc11.py`. It takes from
the script the code of each text (`rust_views`, on that lexer, which the judge of the receipts loads too)
and each step from a `mod` item to the files that the item names (`module_names` and `module_steps`, on
which that script's `module_walk` takes a test ID to its file). A `mod` item is therefore read here as it is
read there:

- An item opens a line, behind the lines of its attributes, as rustfmt writes it. An item that shares a line
  with an attribute or with the brace of the block around it is not read.
- A name is read as rustc reads an identifier: a letter, a digit, `_` and each character outside ASCII that
  is no blank, so a combining mark ends no name, and two names are one where their NFC forms are. A raw
  identifier, `r#type`, is the module `type`.
- An item inside a fn body, a `macro_rules!` arm, a block expression or the braces of a macro call declares
  no module: only an item that stands in its file's top or in the inline `mod` blocks around it does.
  Neither does an item in the parentheses or the square brackets of a macro call that stands where no item
  stands, as one that a `const` is set to or one that is a type: such a call gives an expression or a type,
  and an item in its input is local to a block there. An item in the parentheses or the square brackets
  of a call that stands where an item stands is an item of its place.
- An item under `#[cfg(any())]` or `#[cfg(false)]`, which no build compiles, names no file, and neither
  does an item in a block under one, nor any item of a block or a file that opens with the inner form,
  `#![cfg(any())]` or `#![cfg(false)]`. A file opens with it behind a shebang line too, which rustc passes
  over. The attribute is one of these itself, under the raw identifiers `r#cfg` and `r#any` and with a comma
  behind its predicate as well: the same words inside a `cfg_attr` are attributes only where its condition holds,
  which is not weighed, so the item below them names its file.
- An attribute of an item or of an `include!` call is read by its tokens, wherever its lines break: with
  blank or a line's end behind its `#`, on the line of the item before, behind a form feed, and above an
  attribute whose brackets nest to any depth, it is the item's attribute, so `#[cfg(any())]` written that way
  takes the item out and a `path` value written that way names its file.
  An inner attribute at a scope's head is read behind another whose brackets nest to any depth.
  Blank between two tokens of an attribute is what rustc's lexer reads as blank, the marks of direction
  U+200E and U+200F with it.
- Where two or more items of one name stand in one place, as one under `#[cfg(kani)]` with a `path` value
  beside one under `#[cfg(not(kani))]` without, each names its files, and the module is all of them.
- An item of a file that another includes with `include!("file")`, at a line's start, is an item of the
  place that includes it. The included file owns its directory: `mod x;` in a file included as
  `"inc/parts.rs"` names `inc/x.rs`, and a `path` value there is relative to `inc/`. An included file that
  the shared walk cannot read adds no item, and the file that includes it keeps its own. A call under
  `#[cfg(any())]` or `#[cfg(false)]`, or inside a group of a macro call under one, is in no build, and its
  file adds no item either.
- A file that the shared walk cannot read, one that is no UTF-8 or one with a block comment that its end
  cuts, declares nothing.

- A file is a module of the crate under the `src/` directory nearest its name, by its name: `a/b.rs` and
  `a/b/mod.rs` are the module `a::b`, and `lib.rs` and `main.rs` at the top of `src/` are the crate's
  root. The name alone says so: no `mod` item without a value is looked for, and a file that no item
  declares is read as that module too. A file that a `mod` item names by a `path` attribute, plain or inside
  `cfg_attr`, is the module of that item instead, in the crate of the file that holds the item, and a file
  that such a file declares is a module below it, with the files that its own `path` values name, and no
  module by its name:
  `#[path = "kept_model.rs"] mod kept_model;` in `workers.rs` makes `kept_model.rs` the module
  `workers::kept_model`. Such a file is the module of its name as well where an item without a value
  declares it by that name, in no block with a value and in a file above it that is the module of its own
  name: `mod twice;` in `lib.rs` beside `#[path = "twice.rs"] mod again;` in `host.rs` makes `twice.rs`
  both `twice` and `host::again`. The chain from the module of its name is followed like any other, and
  a file that it reaches is weighed the same way, in turn, until no file gains a module: where `twice.rs`
  names a file by a value in a block and declares it there by its name too, that file is both modules
  below `twice`. The value is a string or a raw string, `r"kept_model.rs"`, and it is
  read as rustc reads it: from the directory of the file that holds the item, and for an item in inline
  `mod` blocks from that directory and the names of the blocks, behind the file's own stem where the file
  is no `mod.rs`, no root file and no file that a value names; a block with a value of its own is the
  directory that its value names. An item or a block whose values all stand inside `cfg_attr` names its
  default place as well, the one of an item without a value, since a build that meets no condition takes
  it: `#[cfg_attr(loom, path = "sync_loom.rs")] mod sync;` makes `sync_loom.rs` and `sync.rs` the module
  of the item. An item without a value that stands beside an item of its name with one names its default
  place for that module too. A file under one crate's `src/` that an item of another crate names is a
  module of both. A file under no `src/` that no item names has no subject.
- A file with an inline `mod verification { .. }` block is read from that block alone. A file named
  `*_kani.rs`, and a file with no such block, is read whole. The block is the first module of that very
  name in the code: a module `verification_helpers` is no block, and an item whose name a semicolon follows
  declares the module in a file of its own. The block ends at the brace that closes it.
- Each `use` declaration of the code, from the word `use` to the next semicolon, gives the full paths of
  its tree (`a::{b, c::d as e}` gives `a::b` and `a::c::d`). Each qualified path that starts with `crate::`
  or `super::` counts wherever it stands: in the code, in a signature or a body, with or without comments
  between its segments, and written in a comment or a literal. In the words of a comment or a literal a
  character outside ASCII that continues no identifier, as a quotation mark or a dash of prose, is read as a
  blank: a path starts behind one, and two paths that one joins are two.
- `crate::x` is the module `x` of the crate. A run of `super` in the block is counted from the block, whose
  parent is the file's module. In a file read whole it is counted both from the file's module and from a
  module inside the file, since such a file imports at its top and inside its harness module. A file that
  is a module of two crates is read in each.
- `src/lib.rs` and `src/main.rs` are counted as a module `lib` or `main` one below the crate's root, as the
  map's reader counted them: one `super` from a module inside such a file read whole, and two from a module
  two deep or from its block, name a module of the root. Such a file is the crate's root module as well, so
  one `super` in its block names a module of the root too.
- A module path resolves to the file of its longest prefix that is a module of the crate: the file that an
  item names for it by a `path` attribute, or else `a/b.rs` or `a/b/mod.rs` where that file is the module
  of its name. A segment written as a raw identifier, `r#type`, is the module `type`, and a segment is read
  as a name of an item is, a letter outside ASCII and a combining mark included, up to where its characters
  stop being an identifier, as a mark of prose behind a path in a comment does. Where one name is left
  behind a prefix of two or more segments, the name is an item that the module may export from a file
  below it, so each Rust file under `a/b/`, and each file that an item makes a module below `a::b`, is a
  subject too.
- The file itself is no subject of its own, and neither is a test module: a file whose module path, by
  its name or by an item, has a segment that ends in `_tests`, or ends in the segment `tests` below
  another. Where items name two files for one module, as two `cfg_attr` values on one item do, and the file
  is one of them, a path into that module gives the other file.

The rule reads the words of a file, not their meaning: a path in a comment counts, a path or a `path` value
that a macro builds does not, the condition of a `cfg` is not weighed but for the two forms above, and a
name brought in by a glob import resolves to the module that the glob names. `check` therefore holds a
list to this rule and to nothing more.

`scripts/test-agent-hooks.py`, which the `comment-policy` job runs on every pull request, calls `faults` on
its checkout, so a change fails there until `write` has run and the list is committed where it adds, removes
or renames a harness or a model, changes what one imports, changes a `mod` item that names a file by a
`path` attribute or that declares such a file by its name, or adds, removes or renames a Rust file under a
crate's `src/` that an import resolves to or that lies below a module whose item is imported. The last two
kinds touch no harness and no model: a new file below `a/b/` enters the row of each file that imports an
item of the module `a::b`. A change to the lexer or to the walk of `scripts/verify-receipts.py` that moves a
row fails there the same way.

Both forms read the files that Git tracks: the index names them, and `git grep` searches them as the checkout
holds them. A file that is new, removed or renamed and not yet staged (`git add`, `git rm`, `git mv`) is
therefore read as the index has it, so stage such a change before `write`; the list is otherwise the one of
the tree before the change, and the job refuses it.

Exit 0: `write` wrote each list, or `check` found each list as `write` gives it. Exit 1: `check` prints one
line for each list that differs. Exit 2: a call with other arguments, a map that cannot be read, an entry
whose `listed_in` is not one path below the top of the checkout without a glob character, is a symbolic link
or resolves to a place outside the checkout, a failed git command, or a `scripts/verify-receipts.py` or its
lexer, `scripts/judge-rc11.py`, that cannot be loaded: one that is absent, fails on load or ends its load with
an exit of its own.
"""

import bisect
import importlib.util
import itertools
import json
import os
import posixpath
import re
import subprocess
import sys
import unicodedata
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MAP = "verification/artifact-maps.json"
WRITE = "python3 scripts/subject-lists.py write"


def load_receipts():
    """Return `scripts/verify-receipts.py`, which stands beside this program, loaded as a module: its
    `rust_views` is the code view of every text read here, and its `module_steps` each step from a `mod` item
    to the files that the item names."""
    spec = importlib.util.spec_from_file_location(
        "verify_receipts", Path(__file__).resolve().with_name("verify-receipts.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


LOADED = "scripts/verify-receipts.py"
try:
    RECEIPTS = load_receipts()
    # The script loads its lexer at its first code view, which `lists` asks for. Loaded here, a lexer that is
    # absent or fails on load ends the program as the script's own fault does.
    LOADED = "scripts/judge-rc11.py, the lexer of scripts/verify-receipts.py,"
    RECEIPTS.rust_lexer()
# The program reads no code without the script and its lexer, whatever stops the load: a fault, or an exit of the
# loaded file itself, whose status would stand for the program's.
except (Exception, SystemExit) as fault:
    if __name__ != "__main__":
        raise
    print(f"subject-lists: {LOADED} cannot be loaded: {fault!r}", file=sys.stderr)
    sys.exit(2)
# A `use` declaration up to its semicolon, read over masked code.
USE = re.compile(r"\buse\s+([^;]+);")
# A qualified path from the crate's root or a parent module, each segment a run of the characters of a name
# as the shared `ITEM` takes them. In masked code, blank may stand between its segments, where a comment
# stood; in the words of a comment or a literal it is read as one word.
SEGMENTS = rf"(?<!{RECEIPTS.NAME_CHARACTER})((?:crate|super)(?:%s::%s(?:r#)?{RECEIPTS.NAME_CHARACTER}+)+)"
QUALIFIED = re.compile(SEGMENTS % (r"\s*", r"\s*"))
WRITTEN = re.compile(SEGMENTS % ("", ""))
GLOB = re.compile(r"[*?\[]")
# Over masked code: the item of the module `verification` up to its brace or its semicolon.
BLOCK = re.compile(r"\bmod\s+verification\s*([;{])")
# Over a file's text: the word `path` ahead of a `=` or of a comment, and an `include!`. Each `path` value
# has the word so, in code, and a file with neither names no file by a value, itself or through a file that
# it includes, so it is not walked.
NAMED = re.compile(r"\bpath\s*(?:=|/[/*])|\binclude!")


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


def segments_of(full):
    """Return the segments of one path as the names that rustc gives them: each without the `r#` of a raw
    identifier and in NFC, in which rustc compares two names. A segment ends where its characters stop being
    an identifier, as a mark of prose behind a path in a comment does, and the path ends with it."""
    found = []
    for segment in full.split("::"):
        word = RECEIPTS.word_of(segment.strip())
        name = next((word[:end] for end in range(len(word), 0, -1) if word[:end].isidentifier()), "")
        found.append(unicodedata.normalize("NFC", name or word))
        if name != word:
            break
    return found


def verification_block(masked):
    """Return where the inline `mod verification { .. }` block stands in the masked code of a file: the
    offsets of the word `mod` and of the end of the brace that closes the block, or of the code's end where
    none does, or None where the file has no such module or declares it in a file of its own. The block is
    the first module of that very name, and what follows the name, a brace or a semicolon, says which of the
    two the item is."""
    item = BLOCK.search(masked)
    return None if not item or item.group(1) == ";" else (
        item.start(), RECEIPTS.closing(masked, item.end() - 1) or len(masked))


def source_of(path):
    """Return the `src/` directory nearest the name of a Rust file, with its closing slash, or None for a
    file under none and for a file that is no Rust file."""
    at = ("/" + path).rfind("/src/")
    return path[:at + len("src/")] if at >= 0 and path.endswith(".rs") else None


def module(source, path):
    """Return the module path that its name gives the Rust file at path under the directory source, which
    ends in `src/`, as a list of segments. A crate's root file, `lib.rs` or `main.rs`, is the root module,
    the empty path."""
    inner = path[len(source):-len(".rs")]
    return [] if inner in ("lib", "main") else (inner[:-len("/mod")] if inner.endswith("/mod") else inner).split("/")


def test_module(segments):
    """Whether a module path is a test module's: a segment ends in `_tests`, or the last is `tests` below another."""
    return any(segment.endswith("_tests") for segment in segments) or (segments[-1:] == ["tests"] and len(segments) > 1)


def attached(tree, read, top):
    """Return the modules of each file of the set tree that a `mod` item with a `path` value names, or
    that stands in a block with one, and of each file that such a file declares in turn: the file's path to
    the set of its modules, each the pair of the `src/` directory of the declaring crate and the tuple of
    the module's segments there. `read` gives a file's text, and top is the resolved directory of the
    checkout, under which the shared walk reads each file.

    A file with no `path` value above it is the module of its name, so its items by name are not followed.
    A file that an item of its own crate names by a value is read as that item's module alone, with every
    item in it followed, and so is each file of its crate that such a file declares in turn: none of them
    is followed from the module of its name. An item that names a file already above it in the chain is
    passed over.

    Such a file is the module of its name as well where an item without a value declares it by that name,
    and it is then followed from that module too, and so in turn is each file that this reaches."""
    items = {}

    def items_of(file, owner):
        """Each file of the tree at a place that a `mod` item of file names, as `module_steps` of the shared
        walk gives the places for file as an owner of its directory or not: the file, the names from file's
        module to the item, whether the file owns its directory, the way that leads to it (2 for a `path`
        value of the item, 1 for the item's default place in a block that a value names, 0 for the default
        place by names alone), and whether the item is followed from a file that is the module of its name:
        an item of its name, or a block around it, holds a value. A file that the walk cannot read names
        none."""
        if (file, owner) not in items:
            found = items[file, owner] = []

            def descend(state, names, way, valued):
                for name in RECEIPTS.module_names(state, top):
                    steps = list(RECEIPTS.module_steps(state, name, top))
                    below = names + [RECEIPTS.word_of(name)]
                    named = valued or any(place[-1] for _, places, _ in steps for place in places)
                    for kind, places, _ in steps:
                        for place in places:
                            if kind == "block":
                                descend(place[0], below, 1 if place[1] else way, named)
                                continue
                            target = posixpath.normpath(os.path.relpath(place[0], top))
                            if target in tree:
                                found.append((target, below, place[1], 2 if place[2] else way, named))

            try:
                descend(RECEIPTS.file_scope(top / file, top, owner), [], 0, False)
            except RECEIPTS.Unreadable:
                found.clear()
        return items[file, owner]

    def steps(file, rooted, whole):
        return [(target, names, owns) for target, names, owns, _, named in items_of(file, rooted) if whole or named]

    def follow(found, source, home, file, rooted, whole, above):
        for target, names, target_rooted in steps(file, rooted, whole):
            if target not in above:
                found.setdefault(target, set()).add((source, tuple(home + names)))
                follow(found, source, home + names, target, target_rooted, True, above | {target})

    def by_name(source, file):
        """Whether the file's name makes it rooted: a `mod.rs`, or the root file of the crate at source."""
        return posixpath.basename(file) == "mod.rs" or file in (source + "lib.rs", source + "main.rs")

    def kept(source, file, moved):
        """Whether an item declares the file as the module of its name, at its default place by names alone:
        an item of a file one or more modules above it by name that is the module of its own name. A file of
        moved, the files that a chain of their own crate reached, is that only where it is kept."""
        names = module(source, file)
        for depth in range(len(names)):
            stem = source + "/".join(names[:depth])
            for above in (stem + ".rs", stem + "/mod.rs") if depth else (source + "lib.rs", source + "main.rs"):
                if above not in tree or above == file or above in moved and not kept(source, above, moved):
                    continue
                if any(target == file and way == 0 for target, _, _, way, _ in items_of(above, by_name(source, above))):
                    return True
        return False

    def reached(found):
        """The files of found that a chain of their own crate reached."""
        return {target for target, modules in found.items()
                if any(source == source_of(target) for source, _ in modules)}

    starts = [(source, file) for file in sorted(tree) for source in [source_of(file)]
              if source and ("path" in read(file) or "include!" in read(file)) and NAMED.search(read(file))]
    named = {target for source, file in starts for target, _, _ in steps(file, by_name(source, file), False)
             if source_of(target) == source}
    # The first pass follows each file that no value of its crate names. It also follows, from the module
    # of its name, a file that a chain declares by name below a file with a value, so the second pass leaves
    # out each file that a chain of its own crate reached. Such a file's items were followed in that chain,
    # from the module that the chain gives it, so the second pass loses no file.
    found = {}
    for _ in range(2):
        named |= reached(found)
        found = {}
        for source, file in starts:
            if file not in named:
                follow(found, source, module(source, file), file, by_name(source, file), False, {file})
    # A file that a chain reached is the module of its name too where it is kept, and the chain from that
    # module can reach a file that is kept in turn, so the files are weighed until a round adds none.
    weighed = set()
    while True:
        moved = reached(found)
        due = [file for file in sorted(moved - weighed) if kept(source_of(file), file, moved)]
        if not due:
            return found
        for file in due:
            source = source_of(file)
            weighed.add(file)
            found[file].add((source, tuple(module(source, file))))
            if (source, file) in starts:
                follow(found, source, module(source, file), file, by_name(source, file), False, {file})


def homes(path, declared):
    """Return the modules that the file at path is, as pairs of a `src/` directory and a tuple of segments:
    those that declared, the result of `attached`, holds for it and, where no item of the crate that it
    stands in names it, the module of its name. A file under no `src/` that no item names has none."""
    source, found = source_of(path), sorted(declared.get(path, ()))
    if source and all(crate != source for crate, _ in found):
        found.append((source, tuple(module(source, path))))
    return found


def subjects(tree, path, text, declared):
    """Return the files of the set tree that the file at path, with the content text, names by its imports,
    as the header states the rule. declared is the result of `attached` for the tree."""
    # The masked code is the text with each comment and each literal made blank behind a literal's first
    # character, a comment that the text's end cuts read to that end, so an offset in it is the offset in the
    # text, and a path of the text that starts at a blank of the code is written in a comment or a literal.
    _, code, _ = RECEIPTS.rust_views(text, path, cut=True)
    block = None if path.endswith("_kani.rs") else verification_block(code)
    start, end = block or (0, len(text))
    named = [full for use in USE.findall(code[start:end]) for full in use_paths(" ".join(use.split()))]
    named += QUALIFIED.findall(code[start:end])
    # The words of a comment or a literal hold marks of prose that code does not: a quotation mark or a dash
    # outside ASCII is no character of a name there, so a path starts behind one and ends ahead of one. They are
    # read over a copy of the text, of equal length, in which each character outside ASCII that continues no
    # identifier is a blank.
    prose = re.sub(r"[^\x00-\x7f]", lambda mark: mark[0] if ("_" + mark[0]).isidentifier() else " ", text)
    named += [found.group(1) for found in WRITTEN.finditer(prose, start, end)
              if code[found.start()] != text[found.start()]]
    placed, rust = {}, sorted(file for file in tree if file.endswith(".rs"))
    for file, modules in declared.items():
        for place in modules:
            placed.setdefault(place, set()).add(file)

    def files_of(source, names):
        """The files that are the module names of the crate at source: those an item names, or the one of
        the module's name where that file is the module."""
        stem = source + "/".join(names)
        return placed.get((source, names)) or {file for file in (stem + ".rs", stem + "/mod.rs")
                                               if file in tree and (source, names) in homes(file, declared)}

    found = set()
    for full in named:
        # A raw identifier names the module without its mark: `r#type` is the module `type`, in `type.rs`.
        segments = segments_of(full)
        supers = next((at for at, segment in enumerate(segments) if segment != "super"), len(segments))
        for source, home in homes(path, declared):
            # A root file keeps the reader's count from a module `lib` or `main`, which names the root's
            # modules from a module one or two deep in the file. It is the crate's root module as well, so a
            # `super` is counted from the root too: that adds a path for one `super` of its block and none
            # for a file read whole.
            counted = [home] if home else [(path[len(source):-len(".rs")],), home]
            if segments[0] == "crate":
                targets = [tuple(segments[1:])]
            else:
                # In the block one `super` is the file's module. A file read whole is tried both ways.
                ups = (supers - 1,) if block else (supers, supers - 1)
                targets = [count[:len(count) - up] + tuple(segments[supers:])
                           for count in counted for up in ups if supers and up <= len(count)]
            for target in targets:
                for count in range(len(target), 0, -1):
                    files = files_of(source, target[:count])
                    if not files:
                        continue
                    # The file itself is taken out at the end. A path into a module that is this file alone
                    # takes no file below it; one into a module of this file and another takes the other.
                    if files - {path}:
                        found.update(files)
                        if len(target) - count == 1 and count >= 2:
                            below = source + "/".join(target[:count]) + "/"
                            first = bisect.bisect_left(rust, below)
                            found.update(itertools.takewhile(lambda file: file.startswith(below), rust[first:]))
                            found.update(file for (crate, names), held in placed.items() for file in held
                                         if crate == source and len(names) > count and names[:count] == target[:count])
                    break

    def test_file(file):
        source = source_of(file)
        modules = [names for _, names in declared.get(file, ())] + ([tuple(module(source, file))] if source else [])
        return any(test_module(list(names)) for names in modules)

    return {file for file in found - {path} if not test_file(file)}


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
    tree, found, texts = git(root, "ls-files", "-z"), {}, {}

    def read(path):
        if path not in texts:
            try:
                texts[path] = (Path(root) / path).read_text(encoding="utf-8", errors="replace")
            except OSError:
                texts[path] = ""
        return texts[path]

    # The shared walk keeps each file that it read, by its path; a second call reads the checkout anew.
    RECEIPTS.crate_source.cache_clear()
    RECEIPTS.bounded_text.cache_clear()
    declared = attached(tree, read, Path(root).resolve()) if listed else {}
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
            rows[path if "/" in path else f"./{path}"] = sorted(subjects(tree, path, read(path), declared))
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
