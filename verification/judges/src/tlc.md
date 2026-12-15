# The TLC lane

The TLC lane checks one `Safety` conjunct of one TLA+ model on a scratch copy.

## Selectors

`--model tla/<Model>MC.tla --config tla/<Model>.cfg --invariant NAME`. A row lists each
selector once, in any order; an invocation repeats the row's judge words in the row's order,
as the crate's README states. NAME must be a conjunct that `verification/tlc/expected.json`
lists under `models` for `<Model>.tla`, and a TLA+ identifier (letters, digits and `_`, with
at least one letter, not opening with `WF_` or `SF_`) other than a section keyword of the
configuration, `TRUE` and `FALSE`; `TypeOK` and `Safety` are refused even where the
declaration lists them, since the judge checks `TypeOK` beside NAME and `Safety` is the
conjunction. A model and a configuration of two models, a NAME outside that list (another
model's operator among them), an unknown word and a missing selector are refused with exit 2.

## The copy and its configuration

The judge writes `tla/<Model>.<NAME>.judge.cfg` in the copy, by exclusive create: the
configuration with its one `INVARIANT` or `INVARIANTS` section set to `INVARIANTS TypeOK NAME`
and each `PROPERTY` or `PROPERTIES` section dropped, since a liveness property is another
check. The file name holds NAME, so the commands, and with them the receipt's key, differ from
one conjunct to another. Before it writes, the judge requires `tla` of the copy to be a
directory of regular files alone and refuses an entry of it that is a directory, a link, a Java
`.class` or `.jar` file, or no regular file, as it reads them at that moment, since TLC loads
classes such as `tlc2/overrides/TLCOverrides.class` from below its working directory.

TLC reads its configuration as TLA+ tokens without regard to line breaks. The judge reads it
as runs of letters, digits and `_`, with `WF_` and `SF_` at a run's start as tokens of their
own, string literals with their escapes, and single other characters, with `\*` comments
skipped; where TLC reads one token of several characters, such as `<-`, the judge reads each
character as one, and its refusals below are written for that reading. Before any tool starts it refuses (2):

- a `(*` block comment, and a carriage return outside a CRLF line end;
- a `\` before a letter or a digit, and a `_` after `]`, `>` or `⟩`, tokens that TLC splits
  inside a word;
- a configuration of more than 65,536 lines or 65,536 tokens;
- a section keyword of TLC's grammar (the 22 words of `ModelConfig.ALL_KEYWORDS` in the pinned
  jar) anywhere but the first column of a line, after punctuation or a string included;
- a `CONSTRAINT`, `CONSTRAINTS`, `ACTION_CONSTRAINT`, `ACTION_CONSTRAINTS`, `VIEW`, `SYMMETRY`
  or `CHECK_DEADLOCK` section, since each bounds, reduces or reshapes the search or switches
  its deadlock check;
- a `POSTCONDITION`, `POSTCONDITIONS`, `_POSSIBLE` or `_PERIODIC` section, since TLC runs each
  as a check beside the row's conjunct, as it runs a `PROPERTY`;
- `TypeOK` or NAME followed by `=`, `<-` or `(`, a binding that replaces an operator the judge
  checks;
- a targeted header (`INVARIANT`, `INVARIANTS`, `PROPERTY`, `PROPERTIES`) with no name on its
  line, and a targeted section that continues past its header line: the next line that holds
  a token must open with a section keyword;
- no `INVARIANT` or `INVARIANTS` section, or more than one.

Every configuration under `tla/` rewrites. The binding refusal covers `TypeOK` and NAME
themselves. A binding of an operator that either one uses changes what TLC checks as well;
the receipt's sha256 of each file under `tla/` records such a binding, and this refusal does
not.

## The commands

In `tla/` of the copy the judge runs, as its build phase and its run phase,

```text
java -cp <jar> tla2sany.SANY <Model>MC.tla
java -Xmx4g -XX:+UseParallelGC -cp <jar> tlc2.TLC -workers 1 -fp 0 -seed 1 -config <Model>.<NAME>.judge.cfg <Model>MC.tla
```

The jar must be one absolute Java class path entry: a relative path, which an `@` opens as
the Java launcher's argument file, a path that holds `:`, or one whose file name is `*`, is
refused (2). `java` is a bare name or an absolute path; a relative path or one that opens with
`@` is refused (2), since the phases run in the copy. One worker makes a violation's state counts repeat from run to run.

## Decision lines

The lines below were recorded with Temurin 21.0.12.1 and the TLA+ tools jar `2.0 2026-10-06`
on an aarch64 worker: the completed search, the violation of `ServedWhereWritten` and Java's
out of memory on `Device`; SANY's semantic error on `Device` with one conjunct renamed; and
SANY's parse error, a violation by the initial state, a deadlock and a search over no state on
small scratch models, whose lines the cases put after a `DeviceMC` banner. The other cases of
`tlc_tests.rs` edit one recorded line each, a violated `TypeOK` among them. The judge reads
the rows in this order.

| Lines | Outcome |
| --- | --- |
| SANY or TLC: a line of either stream that starts `Error: Java ran out of memory.` or equals `Error: Out Of Memory. There are probably too many initial states.`; or `java.lang.OutOfMemoryError` that opens a line or follows `Exception in thread "<name>" `, `Caused by: ` or `The exception was a ` | incomplete (3), before every row below |
| SANY: a line of either stream that starts, after its indent, with `*** Errors:`, `***Parse Error***` or `Fatal errors` | tool failure (2) |
| SANY: exit 0 and the standard output line `Semantic processing of module <Model>MC` | TLC runs |
| SANY: any other run | tool failure (2) |
| TLC: a line of either stream that starts `Warning: The invariant ` and holds ` is a constant-level formula`, TLC's word that it evaluates the invariant on no state | tool failure (2) |
| TLC: a standard error line that starts `Error:` | tool failure (2) |
| TLC: a count line on standard error | tool failure (2) |
| TLC: exit 0; on standard output `Model checking completed. No error has been found.` once, no line that starts `Error:` (the trace heading included), and one count line `G states generated, D distinct states found, Q states left on queue.`, with Q equal to 0, D at most G and D above 0 | credited (0) |
| the same with D equal to 0 | mismatch (1): an unmet witness, whose detail names neither `TypeOK` nor NAME |
| TLC: exit 12, no completion line, and the one standard output error line `Error: Invariant X is violated.` or `Error: Invariant X is violated by the initial state:`, X being `TypeOK` or NAME | mismatch (1) naming X |
| TLC: exit 11, no completion line, and the one standard output error line `Error: Deadlock reached.` | mismatch (1) |
| any other output | tool failure (2) |

The line `Error: The behavior up to this point is:` heads a trace, and the judge reads it as no
error line of its own. A count line is a line that opens with a decimal G and ` states generated, `
and holds ` distinct states found, `, whole or cut. One with Q other than 0, D above G, a count
that is no plain decimal or a cut tail is no drained search, and a second count line refuses the
credit.

## Pins

| Tool | Probe | Pin |
| --- | --- | --- |
| `java` | the quoted version on the first line of `java -version`'s standard error | `java` |
| the jar | its sha256 | `jar.sha256` of `verification/tlc/expected.json` |
| the jar | `Implementation-Version` of `META-INF/MANIFEST.MF` (its name read without regard to ASCII case, its main section ending at the first blank line, lines ending in CR LF, LF or CR), which the JDK's own `jar` tool extracts: `java -m jdk.jartool/sun.tools.jar.Main --extract --file <jar> META-INF/MANIFEST.MF` | `tla2tools` |

Each probe parser returns the line it read, for the receipt, and the version it compares with
the pin, in that order.

`JUDGE_JAVA` and `JUDGE_TLA_TOOLS_JAR` name the tools by absolute paths. Where one is unset,
the judge takes the first executable `java`, or the first regular file `tla2tools.jar`, in an
absolute directory of `PATH`, and puts its absolute path into the commands; a relative
directory of `PATH` is skipped, and a `PATH` that is not UTF-8 is refused. With no tool found,
the plan keeps the bare name, which a replay reads and which a live run refuses where it takes
each tool's sha256. A live run copies the jar once into a directory of its own in the judge's
scratch, takes the sha256 of the bytes it writes there, and the probes, the build phase (SANY)
and the run phase (TLC) all start the same `java` with that copy, so the jar's sha256 in the
receipt is that of the bytes Java reads, and the JVM resolves the manifest's relative
`Class-Path` entries (`CommunityModules-deps.jar`, `CommunityModules.jar`) beside the copy,
where none stands. The recorded command keeps the jar's own path. After the last phase the
judge takes the sha256 of `java` again and refuses (2) a tool that changed. The plan refuses a
jar that Java would read as more than one class path entry before any phase starts. The probe
`jar-manifest` runs in its own directory `jar-manifest.dir` of the evidence, which then holds
the extracted manifest, so `--evidence` reads the same manifest again. A replay takes the same
tool variables and `PATH` as the run it replays, since the command it compares holds the
tools' paths.

Limit: `java` stands in the grader's own prefix and is hashed by path before the first phase and
after the last; a tool replaced between the two hashes and put back before the second is not
seen.

## Receipt inputs

The sha256 of every tracked file of the copy but the records that grading rewrites, as the
crate's README states. The declaration, `tla/<Model>MC.tla` and `tla/<Model>.cfg`, which the plan reads, must stand among
the copy's inputs with the same sha256, in a live run and in a replay alike.
