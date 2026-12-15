# The Quint lane

The Quint lane checks one invariant of one case module under `verification/statements/` by
simulation, on a scratch copy.

## Selectors

`--case verification/statements/<file>.qnt --main M --invariant I --seed S --max-samples N
--max-steps K`, each once, in any order. The case is one file directly under
`verification/statements/` whose name is letters, digits, `-` and `_` before `.qnt`, and it
must stand as a regular file in the tree. M and I are Quint names (a letter or `_`, then
letters, digits and `_`). S, N and K are decimal numbers without a sign or a leading zero, N at
least 1, since Quint reads `--max-samples 0` as an argument error. A case outside
`verification/statements/`, an unknown word and a missing selector are refused with exit 2.

## The command

At the root of the copy the judge runs the Quint lane's form:

```text
quint run <case> --main M --backend typescript --seed S --max-samples N --max-steps K --invariant I --witnesses I
```

`quint` is a Node.js script that runs under the first `node` on `PATH`. Where `JUDGE_NODE` names
a `node`, the judge puts its directory first on the `PATH` of every phase, the probes included,
and the command in the receipt holds that `PATH`. The lane has no build phase.

## Decision lines

The lines below were recorded from runs of Quint 0.33.0 under Node.js v24.22.3 on case
modules of `quint/keyops.qnt` on an aarch64 worker; the recorded cases of `quint_tests.rs`
hold them.

| Lines | Outcome |
| --- | --- |
| a line that starts `Error [QNT` after its indent, on either stream: a parse or type error, though Quint exits 1 for it as for a violation | tool failure (2) |
| exit 0, `[ok] No violation found (` once, no `[violation]` line, and the one witness line `I was witnessed in W trace(s) out of E explored (` with W and E equal to N | credited (0) |
| the same with E other than N | mismatch (1): the run explored E traces of N |
| the same with W other than N | mismatch (1): I was witnessed in W traces of N |
| exit 1, `[violation] Found an issue (` once on standard output and `error: Invariant violated` on standard error | mismatch (1) naming I from the row, since Quint's lines do not name it |
| any other output, such as `error: [QNT404] Name 'I' not found` with `error: Argument error` | tool failure (2) |

## Pins

| Tool | Probe | Pin |
| --- | --- | --- |
| `node` | `node --version`, its one line less the leading `v` | `node` |
| `quint` | `quint --version`, its one line, under the probed `node` | `quint` |

`JUDGE_NODE` and `JUDGE_QUINT` name the tools by absolute paths. Where one is unset, the judge
takes the first executable `node` or `quint` in an absolute directory of `PATH`; with none
found, the plan keeps the bare name, which a replay reads and a live run refuses where it takes
the tool's sha256. A `PATH` that is not UTF-8 is refused. The receipt records the sha256 of
each, the file that `quint`'s link names for `quint`.

## Receipt inputs

The sha256 of the case module, of every tracked `.qnt` file under `quint/`, and of
`verification/quint/package-lock.json`. The case module the plan reads must stand among the copy's inputs with
the same sha256, so an untracked or changed case module is refused.
