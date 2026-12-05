#!/usr/bin/env python3
"""Refuse a commit whose tree holds a benchmark's target, crate, path or line, or a profiler's output.

Usage:
  scan-research-artifacts.py [--head REV]

The head defaults to `HEAD`. The scan reads the commit's tree and blobs through Git, so the working tree and the
index never change its verdict and stay as they were. It reads the tree from its top, so neither the directory it
runs in nor a work tree above the checkout, as `GIT_WORK_TREE` or `core.worktree` can name one, changes its
verdict. It judges the whole tree of the head and needs no base: a
path that stood before the head's last commits is refused like one they add. It refuses seven things, each with
one line on stdout, `refuses CLASS:PATH DETAIL`:

- `bench-target`: a `Cargo.toml` anywhere in the tree declares a bench target, as a `[[bench]]` table or as an
  entry of an inline `bench = [..]` array. DETAIL is the target's `name`, or `(unnamed)`. A top-level `bench` key
  of any other shape counts as one target. A `bench = false` key of a library or a binary declares no target.
- `bench-crate`: a dependency table of a `Cargo.toml` names a benchmark harness crate, a name of `BENCH_CRATES`
  with `_` read as `-` and case set aside. The tables are `dependencies`, `dev-dependencies` and
  `build-dependencies` of the package, of `[workspace]` and of each `[target.X]`. A dependency is the crate its
  `package` key names, or else its own key. DETAIL is the crate and its table.
- `benches-path`: a path lies under a directory named `benches`. Cargo builds each file of a package's
  `benches/` directory as a bench target without a table.
- `bench-path`: a component of the path, a directory or the file itself, is named `bench` or `benchmarks`.
- `bench-line`: a file whose name ends in `.rs` holds a line that starts, behind whitespace alone, with
  `#[bench]` or with `#![feature(..)]` whose list holds `test`. DETAIL is the file's first such line. A line in
  a comment or behind other text does not count.
- `profile-output`: a file's name is one a profiler writes, a row of `PROFILE_OUTPUT`. DETAIL names the kind.
- `stale-admission`: an entry of the admissions file admits nothing the scan refuses in the tree.

The admissions file is `verification/end-to-end-benchmarks.json` at the head, a JSON object whose one key
`admitted` holds a list of objects, each of one of two forms, with string values. An entry with the keys
`manifest`, `name` and `reason` admits the bench target `name` of the `Cargo.toml` at `manifest`, and the paths
`benches/<name>.rs` and `benches/<name>/..` in that manifest's directory with the lines they hold. It admits no
other target of the manifest and no other path. It admits those paths only where Cargo builds the target from
them: the tree holds a file at `manifest`, and that manifest declares the bench target `name`, or declares no
such target and holds a `[package]` that does not set `autobenches = false`. A declared target with a `path`,
read as the manifest writes it, narrows this: the file `benches/<name>.rs` is admitted where the `path` is that
file, and the directory where the `path` is that file or a file below the directory, written without a `..`. The
scan does not read the package's edition. Where it admits a target or a path, it also admits the benchmark crates
of that manifest, and of no other: a crate that the workspace's root declares under `[workspace.dependencies]`
for a member to inherit is refused at the root, also where an entry admits a target of the root manifest itself,
so an admitted benchmark declares its harness crate in its own manifest's package tables. An entry with the keys
`path` and `reason` admits the file at `path`, or with a `/` at its end each path below it, where `benches-path`,
`bench-path` or `bench-line` refuses it; `path` is written from the top of the tree. `name` and `reason` each
hold a character that is not whitespace. An absent file admits nothing. A profiler's output, a bench target and a
benchmark crate have no admission by a path, and no entry admits a path that is a link or a submodule: what an
entry admits is a file of the commit.

The scan matches names, manifest tables and attribute lines. A benchmark written as a test, a module or a
`[[test]]` target outside those paths and without those lines, a harness crate outside `BENCH_CRATES`, and notes,
logs or figures under any name pass it, and so does a profiler's output under a name outside `PROFILE_OUTPUT`.

The manifests are parsed with the first TOML parser this interpreter can import of `tomllib`, `tomli` and the
`tomli` pip vendors, the order `scripts/judge-kani.py` takes.

`scripts/pre-push-checks.py` runs the scan on every commit a push sends, and
`scripts/test-agent-hooks.py` holds its cases and scans the head of the checkout it runs in.

Exit 0 passes, 1 is a refusal, 2 is a head Git cannot read, a manifest or an admissions file that is a link or a
submodule (the scan reads neither as the file it stands for) or that is not UTF-8, a
manifest that is not TOML, a tree with a manifest under an interpreter with no TOML parser, and an admissions
file off the form above: not JSON, another top-level shape, an entry with other keys or a value that is not a
string, a blank `name` or `reason`, a `manifest` that is not a `Cargo.toml` path, a `path` that is empty, starts
with `/` or holds an empty component, `.` or `..`, or one entry listed twice. A report character the output
encoding lacks prints escaped.
"""

import argparse
import importlib
import io
import json
import re
import subprocess
import sys

ADMISSIONS = "verification/end-to-end-benchmarks.json"
MANIFEST = "Cargo.toml"
BENCHES = "benches"
# Each row is what the file is and the expression its base name matches in full.
PROFILE_OUTPUT = (
    ("perf data", re.compile(r"perf\.data(?:\.old)?")),
    ("a flame graph", re.compile(r".*flamegraph\.svg")),
    ("folded stacks", re.compile(r".*\.folded")),
    ("Callgrind output", re.compile(r"callgrind\.out(?:\..*)?")),
    ("Cachegrind output", re.compile(r"cachegrind\.out(?:\..*)?")),
    ("Massif output", re.compile(r"massif\.out(?:\..*)?")),
    ("DHAT output", re.compile(r"dhat-heap\.json|dhat\.out(?:\..*)?")),
    ("a heaptrack record", re.compile(r"heaptrack\..*\.(?:gz|zst)")),
    ("an LLVM profile", re.compile(r".*\.(?:profraw|profdata)")),
)
ENTRY_KEYS = {"manifest", "name", "reason"}
PATH_KEYS = {"path", "reason"}
# A path component with one of these names marks a benchmark's files, whether a directory or a file bears it.
BENCH_COMPONENTS = ("bench", "benchmarks")
# The benchmark harness crates, as crates.io names them, with `_` read as `-`.
BENCH_CRATES = frozenset((
    "bencher", "benchmarking", "brunch", "codspeed", "codspeed-bencher-compat", "codspeed-criterion-compat",
    "codspeed-divan-compat", "criterion", "criterion-cycles-per-byte", "criterion-perf-events", "criterion2",
    "divan", "easybench", "glassbench", "gungraun", "iai", "iai-callgrind", "microbench", "tango-bench",
))
DEPENDENCY_TABLES = ("dependencies", "dev-dependencies", "dev_dependencies", "build-dependencies",
                     "build_dependencies")
# What `git grep` selects, and what a selected line of a Rust file must start with to count.
ATTRIBUTE_LINES = r"^[[:space:]]*#.*(bench|feature)"
BENCH_ATTRIBUTE = re.compile(r"\s*#\s*\[\s*bench\s*\]")
FEATURE_ATTRIBUTE = re.compile(r"\s*#\s*!\s*\[\s*feature\s*\(([^)]*)\)")


class Unjudged(Exception):
    """The scan cannot give a verdict; the message says why."""


def git(*args, passing=(0,)):
    """Return the stdout bytes of `git args`, reading the original objects whatever `refs/replace/` holds.

    An exit status outside passing gives no verdict.
    """
    result = subprocess.run(("git", "--no-replace-objects", *args), capture_output=True)
    if result.returncode not in passing:
        raise Unjudged(f"git {' '.join(args)}: {result.stderr.decode(errors='replace').strip()}")
    return result.stdout


def tree_paths(head):
    """Return the path of every file, link and submodule in the tree of head, undecodable bytes kept as escapes,
    and the set of those paths that are regular files."""
    paths, regular = [], set()
    for entry in git("ls-tree", "-r", "-z", "--full-tree", head).split(b"\0"):
        if entry:
            mode, _, path = entry.partition(b"\t")
            paths.append(path.decode(errors="surrogateescape"))
            if mode.startswith(b"100"):
                regular.add(paths[-1])
    return paths, regular


def blob_text(head, path, regular):
    """Return the UTF-8 text of the blob at path in head, a path of regular.

    A link's blob is its target's name and a submodule has none, so the scan reads neither as the file.
    """
    if path not in regular:
        raise Unjudged(f"{path} is a link or a submodule, and no regular file")
    try:
        return git("cat-file", "blob", f"{head}:{path}").decode()
    except UnicodeDecodeError as error:
        raise Unjudged(f"{path}: {error}") from error


def toml_parser():
    """Return the first importable TOML parser, or None where this interpreter has none."""
    for name in ("tomllib", "tomli", "pip._vendor.tomli"):
        try:
            return importlib.import_module(name)
        except ImportError:
            continue
    return None


def shown(text):
    """Return text as a report line names it, quoted when it holds a character that is not printable."""
    return text if text.isprintable() else repr(text)


def manifest_tables(parser, path, text):
    """Return the tables of the manifest text at path."""
    try:
        return parser.loads(text)
    except ValueError as error:
        raise Unjudged(f"{path} is not TOML: {error}") from error


def bench_targets(tables):
    """Return (name, path) for each bench target the manifest tables declare, None for a key that is no string.

    Cargo reads the top-level `bench` key, which `[[bench]]` tables and an inline array both set. A `bench` key of
    any other shape counts as one target, so a manifest Cargo would refuse is not read as holding none.
    """
    declared = tables.get("bench", [])
    if not isinstance(declared, list):
        declared = [declared]
    return [tuple(entry.get(key) if isinstance(entry, dict) and isinstance(entry.get(key), str) else None
                  for key in ("name", "path")) for entry in declared]


def bench_crates(tables):
    """Return (crate, table) for each benchmark crate a dependency table of the manifest tables names.

    The tables are those of the package, of `[workspace]` and of each `[target.X]`. A dependency is the crate its
    `package` key names, or else its own key.
    """
    owners = [("", tables)]
    if isinstance(tables.get("workspace"), dict):
        owners.append(("workspace.", tables["workspace"]))
    if isinstance(tables.get("target"), dict):
        owners += [(f"target.{name}.", table) for name, table in tables["target"].items() if isinstance(table, dict)]
    found = []
    for prefix, owner in owners:
        for key in DEPENDENCY_TABLES:
            for name, spec in (owner[key].items() if isinstance(owner.get(key), dict) else ()):
                package = spec.get("package") if isinstance(spec, dict) else None
                crate = package if isinstance(package, str) else name
                if crate.lower().replace("_", "-") in BENCH_CRATES:
                    found.append((crate, f"{prefix}{key}"))
    return found


def bench_lines(head):
    """Return (path, line number, attribute) for the first `#[bench]` or `#![feature(test)]` line of each Rust file.

    A line counts where the attribute starts it, so one inside a comment or behind other text does not.
    """
    # `git grep` reads a tree below the place its directory has in the work tree, so the pathspec names the top
    # of the tree and `--full-name` prints each path from there, whatever directory the scan runs in and whatever
    # work tree the caller or the repository's configuration names. `--no-literal-pathspecs` keeps the
    # pathspec's magic under `GIT_LITERAL_PATHSPECS`. The other options fix the form of a record whatever the
    # reader's configuration sets (`color.*`, `grep.column`, `grep.patternType`), and `--text` reads a file
    # that an attribute marks as binary.
    out = git("--no-literal-pathspecs", "grep", "--no-color", "--no-column", "--text", "--full-name", "-z", "-n",
              "-E", "-e", ATTRIBUTE_LINES, head, "--", ":(top)", passing=(0, 1))
    found, at = {}, 0
    while at < len(out):
        name_end = out.index(b"\0", at)
        number_end = out.index(b"\0", name_end + 1)
        line_end = out.index(b"\n", number_end + 1)
        path = out[at + len(head) + 1:name_end].decode(errors="surrogateescape")
        text = out[number_end + 1:line_end].decode(errors="replace")
        at = line_end + 1
        if not path.endswith(".rs") or path in found:
            continue
        feature = FEATURE_ATTRIBUTE.match(text)
        if BENCH_ATTRIBUTE.match(text):
            found[path] = (int(out[name_end + 1:number_end]), "#[bench]")
        elif feature and "test" in (item.strip() for item in feature.group(1).split(",")):
            found[path] = (int(out[name_end + 1:number_end]), "#![feature(test)]")
    return [(path, number, attribute) for path, (number, attribute) in found.items()]


def admissions(head, paths, regular):
    """Return the entries of the admissions file at head; an absent file admits none.

    An entry is `("target", manifest, name)` or `("path", path)`.
    """
    if ADMISSIONS not in paths:
        return []
    try:
        data = json.loads(blob_text(head, ADMISSIONS, regular))
    except ValueError as error:
        raise Unjudged(f"{ADMISSIONS} is not JSON: {error}") from error
    if not isinstance(data, dict) or set(data) != {"admitted"} or not isinstance(data["admitted"], list):
        raise Unjudged(f"{ADMISSIONS} is not an object whose one key `admitted` holds a list")
    entries = []
    for at, entry in enumerate(data["admitted"]):
        where = f"{ADMISSIONS}: entry {at}"
        if not isinstance(entry, dict) or set(entry) not in (ENTRY_KEYS, PATH_KEYS):
            raise Unjudged(f"{where} is not an object with the keys manifest, name and reason alone, or with the "
                           "keys path and reason alone")
        if not all(isinstance(value, str) for value in entry.values()):
            raise Unjudged(f"{where} holds a value that is not a string")
        if "name" in entry and not entry["name"].strip():
            raise Unjudged(f"{where} names no target")
        if not entry["reason"].strip():
            raise Unjudged(f"{where} gives no reason")
        if "path" in entry:
            if any(part in ("", ".", "..") for part in entry["path"].removesuffix("/").split("/")):
                raise Unjudged(f"{where} names a path that is no path from the top of the tree")
            admission = ("path", entry["path"])
        else:
            if entry["manifest"] != MANIFEST and not entry["manifest"].endswith(f"/{MANIFEST}"):
                raise Unjudged(f"{where} names a manifest that is no {MANIFEST} path")
            admission = ("target", entry["manifest"], entry["name"])
        if admission in entries:
            raise Unjudged(f"{where} repeats {' of '.join(reversed(admission[1:]))}")
        entries.append(admission)
    return entries


def covers(admission, path, builds):
    """Return whether the admission admits path.

    A path entry admits its own file, or with a `/` at its end each path below it. A target entry admits its
    target's source file and the paths of its directory, beside a manifest from which Cargo builds that target:
    builds gives, for each manifest of the tree, the source each bench target it declares names (None for none)
    and whether its package lets Cargo find the files of `benches/` by itself. A declared target that names a
    source, as the manifest writes it, is built from the source file and its directory: the file of its name
    where the source is that file, and its directory where the source is that file or a file below the
    directory, written without a `..`.
    """
    if admission[0] == "path":
        return path == admission[1] or (admission[1].endswith("/") and path.startswith(admission[1]))
    _, manifest, name = admission
    declared, found = builds.get(manifest, ({}, False))
    source, home = declared.get(name), f"{manifest[:-len(MANIFEST)]}{BENCHES}/{name}"
    if name not in declared and not found:
        return False
    file = source in (None, f"{BENCHES}/{name}.rs")
    below = source is not None and source.startswith(f"{BENCHES}/{name}/") and ".." not in source.split("/")
    return (file and path == f"{home}.rs") or ((file or below) and path.startswith(f"{home}/"))


def findings(head):
    """Return each refusal of the tree of head as (class, path, detail), sorted."""
    paths, regular = tree_paths(head)
    admitted = admissions(head, paths, regular)
    used, found = set(), []
    manifests = [path for path in paths if path.rsplit("/", 1)[-1] == MANIFEST]
    parser = toml_parser()
    if manifests and parser is None:
        raise Unjudged("no TOML parser (tomllib, tomli or pip's vendored tomli) can read the manifests")
    crates, builds = [], {}
    for manifest in manifests:
        tables = manifest_tables(parser, manifest, blob_text(head, manifest, regular))
        package = tables.get("package")
        finds = isinstance(package, dict) and package.get("autobenches") is not False
        targets = bench_targets(tables)
        builds[manifest] = (dict(targets), finds)
        for name, _ in targets:
            if ("target", manifest, name) in admitted:
                used.add(("target", manifest, name))
            else:
                found.append(("bench-target", manifest, "(unnamed)" if name is None else shown(name)))
        crates += [(manifest, crate, table) for crate, table in bench_crates(tables)]
    marked = {path: [f"line {number} holds {attribute}"] for path, number, attribute in bench_lines(head)}
    for path in paths:
        *directories, base = path.split("/")
        refused = []
        if BENCHES in directories:
            refused.append(("benches-path", "lies under a benches directory"))
        refused += [("bench-path", f"has a component named {name}")
                    for name in BENCH_COMPONENTS if name in (*directories, base)]
        refused += [("bench-line", detail) for detail in marked.get(path, ())]
        # An entry admits a file of the commit: a link or a submodule at a covered path stays refused.
        covering = ([admission for admission in admitted if covers(admission, path, builds)]
                    if refused and path in regular else [])
        used.update(covering)
        if not covering:
            found += [(kind, path, detail) for kind, detail in refused]
        found += [("profile-output", path, f"is named as {kind}")
                  for kind, pattern in PROFILE_OUTPUT if pattern.fullmatch(base)]
    # A benchmark crate is admitted in the manifest of a target entry that admits a target or a path, in a table
    # of the package: one that `[workspace]` declares for its members has no admission.
    homes = {admission[1] for admission in used if admission[0] == "target"}
    found += [("bench-crate", manifest, f"{shown(crate)} in {shown(table)}")
              for manifest, crate, table in crates if manifest not in homes or table.startswith("workspace.")]
    for admission in admitted:
        if admission not in used and admission[0] == "target":
            found.append(("stale-admission", admission[1], f"{shown(admission[2])} admits no bench target and no path"))
        elif admission not in used:
            found.append(("stale-admission", admission[1], "admits no path the scan refuses"))
    return sorted(found)


def main(argv):
    parser = argparse.ArgumentParser(description="Refuse a commit whose tree holds a benchmark target or a "
                                                 "profiler's output.")
    parser.add_argument("--head", default="HEAD")
    args = parser.parse_args(argv)
    try:
        head = git("rev-parse", "--verify", "--end-of-options", f"{args.head}^{{commit}}").decode().strip()
        found = findings(head)
    except Unjudged as error:
        print(f"scan-research-artifacts: {error}", file=sys.stderr)
        return 2
    if not found:
        return 0
    # A character the output encoding lacks prints escaped, so the exit code depends on the findings only.
    stdout = io.TextIOWrapper(sys.stdout.buffer, encoding=sys.stdout.encoding, errors="backslashreplace",
                              write_through=True)
    stdout.write("".join(f"refuses {kind}:{shown(path)} {detail}\n" for kind, path, detail in found))
    stdout.detach()
    print(f"scan-research-artifacts: {head[:12]} holds {len(found)} refused; AGENTS.md states the rule under "
          f"\"What gets committed\", and {ADMISSIONS} admits an end-to-end benchmark by name with its reason",
          file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
