# The Quint lane

The Quint lane checks one invariant of one case module under `verification/statements/` by
simulation, on a scratch copy.

## Selectors

`--case verification/statements/<file>.qnt --main M --invariant I --seed S --max-samples N
--max-steps K`. A row lists each selector once, in any order; an invocation repeats the row's
judge words in the row's order, as the crate's README states. The case is one file directly
under `verification/statements/` whose name is letters, digits, `-` and `_` before `.qnt`; it
must stand as a regular file in the tree, and `verification` and `verification/statements`
must be directories of the tree, not links, as the judge reads them at that moment. M and I
are Quint names (a letter or `_`, then letters, digits and `_`) other than the Boolean
literals `true` and `false`, which Quint would read as an expression. S, N and K are decimal
numbers without a sign or a leading zero: S at most 18446744073709551615, N and K at most
9007199254740991, JavaScript's largest safe integer, since Quint reads them as JavaScript
numbers; N at least 1, since Quint reads `--max-samples 0` as an argument error. A case
outside `verification/statements/`, an unknown word and a missing selector are refused with
exit 2.

The judge then reads I's declarations. It reads the case file and each file the case imports,
transitively, with comments and strings set aside, and resolves each `from "P"` as Quint
does: `P.qnt` joined to the importing file's directory. Each import must resolve to a regular
file `quint/<name>.qnt` of the tree, `quint` must be a directory of the tree, and an import
elsewhere, such as a sibling file under `verification/statements/`, is refused. I must be
declared by a `val` or a `def` in one of these files, and by no `action`, `temporal`, `run`,
`var`, `const` or `nondet` in any of them; an action named as the invariant is refused,
though Quint itself runs it and reports it witnessed. M must be a module that the case file
itself declares, outside its comments and strings; a module of a model the case imports is
refused. A scanned file that opens with `#!`, which Quint reads as one token, a carriage return
outside a CRLF line end, which Quint reads as a line end in an imported file, and a run of
letters, digits and `_` that opens with a digit and is no Quint number (`0`, digits with no
leading zero in groups parted by one `_`, or `0x` and hexadecimal digits in such groups),
which Quint reads as a number and a name, are refused. The check reads keywords and names
alone, across every module of each file read: it shows that I is declared as a value or an
operator and by no other kind of declaration in those files. It reads neither I's body nor its
arity: Quint's run of an invariant that is no Boolean, such as a `val` of an integer, ends with
its `Expected a Boolean value` error and exit 1, a tool failure (2). The check runs on the tree
and again on the copy after a mutant applies, so a mutant that declares I otherwise or imports a
file outside `quint/` is refused (2) as the tree's own file would be; a name that another
module of the same file declares as an action is refused, though `--main` names a module where
it is a value.

## The command

At the root of the copy the judge runs the Quint lane's form:

```text
quint run <case> --main M --backend typescript --seed S --max-samples N --max-steps K --invariant I --witnesses I --verbosity 1
```

`--verbosity 1` keeps the example execution's states out of the output, so a state value that
spans lines, such as a string with a line break, adds no line the verdict reads. `quint` is a
bare name or an absolute path; a relative path or one that opens with `@` is refused. `quint`
is a Node.js script that runs under the first `node` on `PATH`; `search` puts the
directory of the probed `node`, an absolute path, first. The lane has no build phase.

## Decision lines

The lines below were recorded from runs of Quint 0.33.0 under Node.js v24.22.3 on an aarch64
worker, on case modules of `quint/keyops.qnt` and, for the runtime error, on a scratch module
that divides by zero; the cases cut the paths of the `at` lines. The other cases of
`quint_tests.rs` edit one recorded line each. The judge reads the rows in this order.

| Lines | Outcome |
| --- | --- |
| a line of either stream that starts `Error [QNT` after its indent: a parse, type or runtime error, though Quint exits 1 for it as for a violation | tool failure (2), before every row below |
| a line of either stream that starts `[error]`, such as Quint's `[error] Runtime error (` result | tool failure (2) |
| a witness line, one that opens with a Quint name and ` was witnessed in `, on standard error | tool failure (2) |
| a line of either stream that starts `[ok]` or `[violation]` and is not the whole `[ok] No violation found (T).` or `[violation] Found an issue (T).` with a nonempty T, a line cut after its parenthesis included | tool failure (2) |
| exit 0; on standard output one line that starts `[ok]`, no line that starts `[violation]` or `error:` on either stream, no line that starts `[ok]` on standard error, and the one witness line `I was witnessed in W trace(s) out of E explored (P%)`, with a nonempty P, among the lines that open with a Quint name and ` was witnessed in `, with W and E equal to N | credited (0) |
| the same with E other than N | mismatch (1): an unmet witness, the run explored E traces of N |
| the same with W other than N | mismatch (1): an unmet witness, the witness count is W of N |
| exit 1; on standard output `[violation] Found an issue (` once, no other line that starts `[violation]` and no `[ok] No violation found (` line; on standard error the one line that starts `error:`, `error: Invariant violated`, and no `[violation]` or `[ok] No violation found (` line | mismatch (1) naming I from the row, since Quint's lines do not name it |
| any other output, such as `error: [QNT404] Name 'I' not found` with `error: Argument error` | tool failure (2) |

An unmet witness's detail starts `unmet witness: ` and states the counts without naming I; a
violation's detail is `Quint: invariant I is violated`, the expectation a mutant of the row
should hold in full. In a passing run the witness counts must be possible, W at most E and E
at most N, or the run is a tool failure.

## Pins

| Tool | Probe | Pin |
| --- | --- | --- |
| `node` | `node --version`, its one line less the leading `v` | `node` |
| `quint` | `quint --version`, its one line, under the probed `node` | `quint` |
| the Quint install, its `node_modules` | the sha256 of its tree, below | `quint-install` |

Each probe parser returns the line it read, for the receipt, and the version it compares with
the pin, in that order.

`JUDGE_NODE` and `JUDGE_QUINT` name the tools by absolute paths. Where `JUDGE_NODE` is unset,
the judge takes the first executable `node` in an absolute directory of `PATH`. Where the judge
has a `node` path, from `JUDGE_NODE` or from `PATH`, it puts that `node`'s directory first on the
`PATH` of every phase, the probes included, and the command in the receipt holds that `PATH`.
Where `JUDGE_QUINT` is unset, the judge takes the first executable `quint` in an absolute
directory of that phase `PATH`, so a `quint` beside the `node` wins, and puts its absolute path
into the probe and the run. With no tool found, the plan keeps the bare name, which a replay
reads and a live run refuses where it takes the tool's sha256. A `PATH` that is not UTF-8 is
refused. The receipt records the sha256 of each, the file that `quint`'s link names for
`quint`.

A live run requires the first line of the `quint` file to be `#!/usr/bin/env node`, the line
that starts the first `node` on the phase's `PATH`, the probed one; another first line is
refused (2). It also takes the sha256 of the whole install: the nearest directory named
`node_modules` above the file that `quint`'s link names, which holds the package
`@informalsystems/quint` and every package it loads, each directory `.bin` of a `node_modules`
directory set aside, since npm fills it with links, and every other entry below it a regular
file or a directory, a link or any other entry refused (2). The digest is the sha256 of a
listing with one line `<sha256 of the file>  <path relative to node_modules>` for each file,
ending in a line feed, the lines in byte order of the paths, the form `sha256sum` prints. On an
aarch64 worker the pinned install held 4,679 such files, 42 MB. It must equal the
`quint-install` pin of `verification/project.yaml`, an item `- quint-install <sha256>`, or the
run is drift (2); a replay compares the recorded digest with the pin the same way, and the
receipt's `tool` holds `quint-install` with its pin and the recorded digest. After
the last phase the judge takes the sha256 of `node` and `quint` and of the install's tree again
and refuses (2) one that changed. Limit: the tools stand in the grader's own prefix and are
hashed by path before the first phase and after the last; a file replaced between the two
hashes and put back before the second is not seen. Each Quint phase writes its streams straight into its
evidence files (`Sink::File`), since Node.js drops queued pipe output at `process.exit`. A
process that `quint` starts and that moves to another process group can write into those files
after the phase ends: the judge decides on the bytes it reads at the phase's end, a replay reads
the files as they stand then, and the receipt holds no digest of them. That is a stated limit of
the Quint lane, as the crate's README states for every `Sink::File` phase.

## Receipt inputs

The sha256 of every tracked file of the copy but the records that grading rewrites, as the
crate's README states. Each file the declaration check reads, the case module
and every model it imports, must stand among the copy's inputs with the sha256 of the bytes the
check read, so an untracked or changed case module or model is refused.
