# 2026-12-31. `kestrike-reconciler help` answers as `--help` does

`help`, alone on the command line, prints the help of
`kestrike-reconciler` on standard output and ends 0, as `--help` and
`-h` do, and a word behind it is refused as behind `--help`
(`parse` in `crates/kestrike-reconciler/src/cli.rs`). The decision was
made in place of the repository's owner, with the change that makes the
help say what each command does and what each exit status asks.

Reason. The program already takes `version` as a first word beside
`--version`, and an operator at a refused start types the bare word. It
ended 2 with `unknown command "help"`, the status of a refused
configuration, on the one question whose answer is the help. The word
reads no file, writes nothing beside standard output and sends no
request, so it widens the set of command lines the program takes by one
line that cannot act.

The other choice was to keep the word refused and to let the usage under
the refusal name `--help`. That leaves an exit 2 which a wrapper reads
as a refused configuration.

Limits. `--help`, `-h` and `help` answer as the first word alone, where
`--version` and `-V` answer at any place of a command line: `help
--version` prints the version, since the version word is answered ahead
of the parse. An executable built before this word refuses it with
`unknown command "help"` and exit 2; the usage that such a build prints
under the refusal names no `help`.
