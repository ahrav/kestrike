# The TLC lane

The TLC lane checks one `Safety` conjunct of one TLA+ model on a scratch copy.

## Selectors

`--model tla/<Model>MC.tla --config tla/<Model>.cfg --invariant NAME`, each once, in any
order. NAME must be a conjunct that `verification/tlc/expected.json` lists under `models` for
`<Model>.tla`. A model and a configuration of two models, a NAME outside that list (`TypeOK`
or another model's operator among them), an unknown word and a missing selector are refused
with exit 2.

## The copy and the commands

The judge writes `tla/<Model>.judge.cfg` in the copy: the configuration with its one
`INVARIANT` or `INVARIANTS` line set to `INVARIANTS TypeOK NAME` and each `PROPERTY` or
`PROPERTIES` line dropped, since a liveness property is another check. A configuration with no
such line, with two, or with a targeted section that continues past its header line is refused:
the next line that is neither blank nor a `\* ` comment must start a configuration keyword
(`CONSTANTS`, `SPECIFICATION`, `INVARIANTS` and the others of TLC's grammar) at its first
column. A configuration that holds a `(*` block comment is refused too. In
`tla/` of the copy the judge then runs, as its build phase and its run phase,

```text
java -cp <jar> tla2sany.SANY <Model>MC.tla
java -Xmx4g -XX:+UseParallelGC -cp <jar> tlc2.TLC -workers 1 -fp 0 -seed 1 -config <Model>.judge.cfg <Model>MC.tla
```

One worker makes a violation's state counts repeat from run to run.

## Decision lines

The lines below were recorded from runs of Temurin 21.0.12.1 and the TLA+ tools on this
lane's models on an aarch64 worker; the recorded cases of `tlc_tests.rs` hold them.

| Lines | Outcome |
| --- | --- |
| SANY exits 0 and prints `Semantic processing of module <Model>MC`, with no `*** Errors:` and no `Fatal errors` | TLC runs |
| any other SANY run, such as `*** Errors: 1` after `Semantic errors:` at exit 0, or `***Parse Error***` at exit 255 | tool failure (2) |
| `Error: Java ran out of memory.` on standard output, or `java.lang.OutOfMemoryError` on either stream, of SANY or TLC | incomplete (3) |
| exit 0, `Model checking completed. No error has been found.` once, `G states generated, D distinct states found, 0 states left on queue.` once with D above 0, and no other line that starts `Error:` | credited (0) |
| the same with D equal to 0 | mismatch (1): no state was checked |
| exit 12 and the one error line `Error: Invariant X is violated.` or `Error: Invariant X is violated by the initial state:`, X being `TypeOK` or NAME | mismatch (1) naming X |
| exit 11 and the one error line `Error: Deadlock reached.` | mismatch (1) |
| any other output | tool failure (2) |

The line `Error: The behavior up to this point is:` heads a trace; the decision reads it as no
error of its own.

## Pins

| Tool | Probe | Pin |
| --- | --- | --- |
| `java` | the quoted version on the first line of `java -version`'s standard error | `java` |
| the jar | its sha256 | `jar.sha256` of `verification/tlc/expected.json` |
| the jar | `Implementation-Version` of `META-INF/MANIFEST.MF`, which the JDK's own `jar` tool extracts: `java -m jdk.jartool/sun.tools.jar.Main --extract --file <jar> META-INF/MANIFEST.MF` | `tla2tools` |

`JUDGE_JAVA` and `JUDGE_TLA_TOOLS_JAR` name the tools by absolute paths. Where one is unset,
the judge takes the first executable `java`, or the first regular file `tla2tools.jar`, in an
absolute directory of `PATH`, and puts its absolute path into the commands; a relative
directory of `PATH` is skipped, and a `PATH` that is not UTF-8 is refused. With no tool found,
the plan keeps the bare name, which a replay reads and which a live run refuses where it takes
each tool's sha256. The probes, the build phase (SANY) and the run phase (TLC) all start the
same `java` with the same jar, and the receipt records the sha256 of both. The probe
`jar-manifest` runs in its own directory `jar-manifest.dir` of the evidence, which then holds
the extracted manifest, so `--evidence` reads the same manifest again. A replay takes the same
tool variables and `PATH` as the run it replays, since the command it compares holds the
tools' paths.

## Receipt inputs

The sha256 of every tracked file under `tla/` and of `verification/tlc/expected.json`. The
declaration the plan reads must stand among the copy's inputs with the same sha256.
