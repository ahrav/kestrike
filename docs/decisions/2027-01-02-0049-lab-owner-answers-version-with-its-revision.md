# A lab build of `kestrike-owner` answers `--version` with its source revision

A build of `kestrike-owner` under `kestrike_lab` keeps its existing
startup sequence, including the attempted lab line on standard error,
before answering a sole `--version` or `-V`. Once that sequence
succeeds, it calls `answer` of `crates/kestrike/src/version.rs` with the
name `kestrike-owner`, its recorded revision and no format rows. With a
recorded revision and successful output, standard output is exactly
`kestrike-owner REVISION` followed by a newline, and the process exits
0. The program reads `KESTRIKE_SOURCE_REVISION` through `option_env!` and
validates it with `revision` in a constant compiled only under the lab
cfg. The existing revision form remains 40 or 64 lowercase hexadecimal
digits with an optional `-dirty`; any other nonempty value fails the lab
build. An absent or empty value gives an unrecorded revision: the answer
attempts `kestrike-owner unrecorded` followed by a newline on standard
output, attempts the diagnostic naming the variable on standard error,
and exits 1. Startup failures retain their existing handling, and the
caller returns `answer`'s status, including 1 when its signal
preparation or output fails.

It prints no format line. Its word `format-set` prints the whole
declared set, and the rule of 2026-12-24 on format lines is for a
shipped binary, which a lab build is not.

With another word after either option, or either option after another
word, neither `--version` nor `-V` changes dispatch: such a command line
gets the answer it got before. A word of this program can open a device,
and the meaning of a command line that opens one does not turn on an
option inside it.

Reason: on a test host the owner is a lab build, and its two companions
of the same build, `kestrike-bind` and `kestrike-inspect`, state their
commit. The owner's existing digest and declared formats do not
themselves name its source commit, so an older owner that declares the
same formats can pass a formats-only comparison.

What it changes in `docs/DECISIONS.md`:

- The entry of 2026-12-26 that opens "`kestrike-bind`,
  `kestrike-client`, `kestrike-soak`, `kestrike-reconciler` and, in a
  lab build, `kestrike-owner` answer the word `format-set`" says that a
  lab build of `kestrike-owner` has no version word. This entry replaces
  that half sentence. The lab build still turns `format-set -V` down at
  status 2, as that entry states, and everything else in it stands.
- The entry of 2026-12-25 that opens "Each of the six binaries that
  answer `--version`" says that `kestrike-owner` keeps the answer of
  2026-12-24. For a default build it does; for a lab build this entry
  stands in its place.
- The entry of 2026-12-24 that opens "`kestrike-owner` gives no version
  answer" stands. Its ground is the default build, which would link the
  native libraries to answer. A lab build links them already.

What it does not show: the revision is the builder's statement of the
source, and no part of the build holds it against a repository. The word
says which commit a build says it is of. It does not show that the bytes
came from that commit. The printed revision does not replace a build
record relating the source tree to the built executable, or a comparison
of that record's digest with the file that is to run.

Rejected as the only on-host answer: a SHA-256 read cannot name a
revision without the build record, and the new version answer does not
replace either that record or the comparison with the executable that
will run.
