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

- A file is a module of the crate under the `src/` directory nearest its name, by its name: `a/b.rs` and
  `a/b/mod.rs` are the module `a::b`, and `lib.rs` and `main.rs` at the top of `src/` are the crate's
  root. The name alone says so: no `mod` item without a value is looked for, and a file that no item
  declares is read as that module too. A file that a `mod` item names by a `path` attribute, plain or inside `cfg_attr`, is the module of
  that item instead, in the crate of the file that holds the item, and a file that such a file declares is
  a module below it, with the files that its own `path` values name, and no module by its name:
  `#[path = "kept_model.rs"] mod kept_model;` in `workers.rs` makes `kept_model.rs` the module
  `workers::kept_model`. Such a file is the module of its name as well where an item without a value
  declares it by that name, in no block with a value and in a file above it that is the module of its own
  name: `mod twice;` in `lib.rs` beside `#[path = "twice.rs"] mod again;` in `host.rs` makes `twice.rs`
  both `twice` and `host::again`. The value is a string or a raw string, `r"kept_model.rs"`, and it is
  read as rustc reads it: from the directory of the file that holds the item, and for an item in inline
  `mod` blocks from that directory and the names of the blocks, behind the file's own stem where the file
  is no `mod.rs`, no root file and no file that a value names; a block with a value of its own is the
  directory that its value names. An item or a block whose values all stand inside `cfg_attr` names its
  default place as well, the one of an item without a value, since a build that meets no condition takes
  it: `#[cfg_attr(loom, path = "sync_loom.rs")] mod sync;` makes `sync_loom.rs` and `sync.rs` the module
  of the item. A file under one crate's `src/` that an item of another crate names is a module of both. An item under `#[cfg(any())]` or `#[cfg(false)]`, which no build compiles, names no
  file. The attribute is one of these two itself: the same words inside a `cfg_attr` are attributes only
  where its condition holds, which is not weighed, so the item below them names its file. A file under no
  `src/` that no item names has no subject.
- A file with an inline `mod verification { .. }` block is read from that block alone. A file named
  `*_kani.rs`, and a file with no such block, is read whole. The block is the first module of that very
  name in the code: a module `verification_helpers` is no block, and an item whose name a semicolon follows
  declares the module in a file of its own. The block ends at the brace that closes it.
- Each `use` declaration of the code, from the word `use` to the next semicolon, gives the full paths of
  its tree (`a::{b, c::d as e}` gives `a::b` and `a::c::d`). Each qualified path that starts with `crate::`
  or `super::` counts wherever it stands: in the code, in a signature or a body, with or without comments
  between its segments, and written in a comment or a literal.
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
  to the end of its word, a letter outside ASCII included. Where one name is left behind a prefix of two or
  more segments, the name is an item that the module may export from a file below it, so each Rust file
  under `a/b/`, and each file that an item makes a module below `a::b`, is a subject too.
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
item of the module `a::b`.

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
import posixpath
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MAP = "verification/artifact-maps.json"
WRITE = "python3 scripts/subject-lists.py write"
# A `use` declaration up to its semicolon, read over the code that `split` gives.
USE = re.compile(r"\buse\s+([^;]+);")
# A qualified path from the crate's root or a parent module, each segment a word as `ITEM` takes a module's
# name, with the letters outside ASCII. In code, blank may stand between its segments, where a comment stood;
# in a comment or a literal it is read as one word.
SEGMENTS = r"\b((?:crate|super)(?:%s::%s(?:r#)?\w+)+)"
QUALIFIED = re.compile(SEGMENTS % (r"\s*", r"\s*"))
WRITTEN = re.compile(SEGMENTS % ("", ""))
GLOB = re.compile(r"[*?\[]")
# Where a comment or a literal may start: a line comment, a block comment, a string, a quote, and a raw
# string from its prefix. A block comment's next opening or closing mark, the rest of a string behind its
# quote, and a character literal: a quote that opens none belongs to a lifetime or a label.
MARK = re.compile(r"""//|/\*|"|'|\b[bc]?r#*\"""")
NEST = re.compile(r"/\*|\*/")
STRING = re.compile(r'(?:\\.|[^"\\])*"', re.S)
CHARACTER = re.compile(r"'(?:\\.[^']*|[^'\\])'", re.S)
INK = re.compile(r"[^\n]")
# Over code: the item of the module `verification` up to its brace or its semicolon, and a brace.
BLOCK = re.compile(r"\bmod\s+verification\s*([;{])")
BRACE = re.compile(r"[{}]")
# Over code: a `mod` item from its word to its brace or its semicolon, and, in the attributes above an
# item, a `path` value up to the quote that opens its string or its raw string and an attribute that is a
# condition no build meets.
ITEM = re.compile(r"\bmod\s+((?:r#)?\w+)\s*([;{])")
PATH = re.compile(r'\bpath\s*=\s*(?:r#*)?"')
NEVER = re.compile(r"#\s*!?\s*\[\s*cfg\s*\(\s*(?:any\s*\(\s*\)|false)\s*\)\s*\]")
# Over a file's text: the word `path` ahead of a `=` or of a comment. Each `path` value has the word so, in
# code, and a file without it is not split.
NAMED = re.compile(r"\bpath\s*(?:=|/[/*])")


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


def split(text):
    """Return the code of a text and its comments and literals. The code is the text with each comment and
    each literal made blank, a space for each character and the line ends kept, so an offset in the code is
    the offset in the text; the two quotes of a string stay, and the marks that open and close a raw string,
    so a reader of the code finds where a string stands. The comments and literals are a list of pairs, the
    offset of each and its text.

    A line comment runs to the line's end, and a block comment to the mark that closes it and each block
    comment nested in it. A string, a byte string and a C string end at the first quote that no backslash
    escapes, and a raw string at the quote with the count of `#` that it opened with; `r#name` is an
    identifier. A quote opens a character or a byte literal where a second quote closes one, and belongs to
    a lifetime or a label otherwise. A comment or a literal that the text's end cuts runs to that end."""
    code, quoted, at = [], [], 0
    while at < len(text):
        mark = MARK.search(text, at)
        start = mark.start() if mark else len(text)
        code.append(text[at:start])
        if not mark:
            break
        opened, closed, end = mark.group(), None, -1
        if opened == "//":
            end = text.find("\n", start)
        elif opened == "/*":
            depth, end = 1, mark.end()
            while depth and end >= 0:
                nest = NEST.search(text, end)
                depth, end = (depth + (1 if nest.group() == "/*" else -1), nest.end()) if nest else (depth, -1)
        elif opened == '"':
            closed = STRING.match(text, mark.end())
            end = closed.end() if closed else -1
        elif opened == "'":
            closed = CHARACTER.match(text, start)
            # A lifetime's quote is code, and the scan goes on behind it.
            end = closed.end() if closed else start
        else:
            closed = '"' + "#" * opened.count("#")
            end = text.find(closed, mark.end())
            end, closed = (end + len(closed), closed) if end >= 0 else (-1, None)
        end = len(text) if end < 0 else end
        if end == start:
            code.append("'")
            end = start + 1
        else:
            blank = INK.sub(" ", text[start:end]) if "\n" in text[start:end] else " " * (end - start)
            if closed and opened.endswith('"'):
                # A string that closed keeps its quotes, and a raw string the marks that open and close it.
                first, last = ('"', '"') if opened == '"' else (opened, closed)
                blank = first + blank[len(first):len(blank) - len(last)] + last
            code.append(blank)
            quoted.append((start, text[start:end]))
        at = end
    return "".join(code), quoted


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


def closing(code, at):
    """Return the offset behind the brace that closes the one at the offset at of the code, or the code's
    length where none does."""
    depth = 0
    for brace in BRACE.finditer(code, at):
        depth += 1 if brace.group() == "{" else -1
        if depth == 0:
            return brace.end()
    return len(code)


def verification_block(code):
    """Return where the inline `mod verification { .. }` block stands in the code of a file, as `split`
    gives it: the offsets of the word `mod` and of the end of the brace that closes the block, or None where
    the file has no such module or declares it in a file of its own. The block is the first module of that
    very name, and what follows the name, a brace or a semicolon, says which of the two the item is."""
    item = BLOCK.search(code)
    return None if not item or item.group(1) == ";" else (item.start(), closing(code, item.end() - 1))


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


def mod_items(text):
    """Return each `mod` item of a file's text that declares a module in a file of its own: the inline
    `mod` blocks that it stands in, outermost first, its name, and the values of the `path` attributes above
    it, plain or inside `cfg_attr`. A block is the pair of its name and of its own such values. Where each
    value of an item or a block stands inside a `cfg_attr`, None follows the values: a build that meets no
    condition takes the default place. The attributes of an item are the code between it and the semicolon
    or the brace ahead of it. A value is the text between its string's quotes, so one with an escape names
    no file, a raw string's value is its text, and a value that a macro builds is not read. An item under
    `#[cfg(any())]` or `#[cfg(false)]`, which no build compiles, and an item in a block under one, is not
    returned; the words of such a condition inside a `cfg_attr` are no such attribute."""
    code, _ = split(text)
    blocks, found = [], []
    for item in ITEM.finditer(code):
        start = item.start()
        above = max(code.rfind(mark, 0, start) for mark in ";{}") + 1
        named = list(PATH.finditer(code, above, start))
        values = [text[name.end():code.index('"', name.end())] for name in named]
        # A plain value stands at the start of its attribute, behind the bracket.
        if named and not any(code[above:name.start()].rstrip().endswith("[") for name in named):
            values.append(None)
        name = item.group(1)[2 * item.group(1).startswith("r#"):]
        around = []
        for block in blocks:
            # A block's end is looked for where an item stands behind its start.
            block[1] = block[1] or closing(code, block[0])
            if start < block[1]:
                around.append(block[2])
        if NEVER.search(code, above, start):
            name = None
        if item.group(2) == "{":
            blocks.append([item.end() - 1, 0, name and (name, values)])
        elif name and None not in around:
            found.append((around, name, values))
    return found


def item_files(file, rooted, blocks, name, values):
    """Return the paths at which one `mod` item of file, as `mod_items` gives it, may have its module's
    file, as rustc looks for it, each with the way that leads to it: 2 for a `path` value of the item, 1
    for the item's default place in a block that a value names, 0 for the default place by names alone. A
    `path` value on the item is read from the directory of file where the item stands in no block. Each
    block around the item adds its name to that directory, behind the stem of file where file is not
    rooted; a block with a `path` value of its own is the directory that the value names instead. The
    default place of an item is `name.rs` or `name/mod.rs` there: an item without a value has it, and so
    has an item or a block whose values all stand inside `cfg_attr`, beside the places of its values. A
    rooted file is a `mod.rs`, a crate's root file, or a file that a `path` value names."""
    places = [(posixpath.dirname(file), "" if rooted else posixpath.basename(file)[:-len(".rs")], 0)]
    for block, moved in blocks:
        places = [(posixpath.join(place, value), "", 1) if value else (posixpath.join(place, stem, block), "", way)
                  for place, stem, way in places for value in moved or [None]]
    return [(posixpath.normpath(posixpath.join(place, *tail)), 2 if value else way)
            for place, stem, way in places for value in values or [None]
            for tail in ([(value,)] if value else [(stem, name + ".rs"), (stem, name, "mod.rs")])]


def attached(tree, read):
    """Return the modules of each file of the set tree that a `mod` item with a `path` value names, or
    that stands in a block with one, and of each file that such a file declares in turn: the file's path to
    the set of its modules, each the pair of the `src/` directory of the declaring crate and the tuple of
    the module's segments there. `read` gives a file's text.

    A file with no `path` value above it is the module of its name, so its items by name are not followed.
    A file that an item of its own crate names by a value is read as that item's module alone, with every
    item in it followed, and so is each file of its crate that such a file declares in turn: none of them
    is followed from the module of its name. An item that names a file already above it in the chain is
    passed over.

    Such a file is the module of its name as well where an item without a value declares it by that name,
    and it is then followed from that module too."""
    items = {}

    def items_of(file):
        if file not in items:
            items[file] = mod_items(read(file))
        return items[file]

    def steps(file, rooted, whole):
        return [(target, [block for block, _ in blocks] + [name], way == 2 or target.endswith("/mod.rs"))
                for blocks, name, values in items_of(file)
                if whole or values or any(moved for _, moved in blocks)
                for target, way in item_files(file, rooted, blocks, name, values) if target in tree]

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
                if any((file, 0) in item_files(above, by_name(source, above), blocks, name, values)
                       for blocks, name, values in items_of(above)):
                    return True
        return False

    def reached(found):
        """The files of found that a chain of their own crate reached."""
        return {target for target, modules in found.items()
                if any(source == source_of(target) for source, _ in modules)}

    starts = [(source, file) for file in sorted(tree) for source in [source_of(file)]
              if source and "path" in read(file) and NAMED.search(read(file))]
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
    moved = reached(found)
    for file in sorted(moved):
        source = source_of(file)
        if kept(source, file, moved):
            found[file].add((source, tuple(module(source, file))))
            if (source, file) in starts:
                follow(found, source, module(source, file), file, by_name(source, file), False, {file})
    return found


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
    code, quoted = split(text)
    block = None if path.endswith("_kani.rs") else verification_block(code)
    start, end = block or (0, len(text))
    named = [full for use in USE.findall(code[start:end]) for full in use_paths(" ".join(use.split()))]
    named += QUALIFIED.findall(code[start:end])
    named += [full for at, words in quoted if start <= at < end for full in WRITTEN.findall(words)]
    placed = {}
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
        segments = [segment.strip()[2 * segment.strip().startswith("r#"):] for segment in full.split("::")]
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
                            found.update(file for file in tree if file.startswith(below) and file.endswith(".rs"))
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

    declared = attached(tree, read) if listed else {}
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
