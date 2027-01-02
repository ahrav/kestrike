# A lab build of `kestrike-owner` answers `--version` with its source revision

A build of `kestrike-owner` under `kestrike_lab` keeps its existing
startup sequence, including the attempted lab line on standard error,
before answering a sole `--version` or `-V`. Once that sequence
succeeds, it calls `answer` of `crates/kestrike/src/version.rs` with the
name `kestrike-owner`, its recorded revision and no format rows. With a
recorded revision it writes exactly `kestrike-owner REVISION` followed
by a newline to standard output, and the process exits 0 behind a
complete write of that line, not for the option alone. The program
reads `KESTRIKE_SOURCE_REVISION` through `option_env!` and
validates it with `revision` in a constant compiled only under the lab
cfg. The existing revision form remains 40 or 64 lowercase hexadecimal
digits with an optional `-dirty`; any other nonempty value fails the lab
build. An absent or empty value gives an unrecorded revision, and such a
build's answer exits 1 behind one of three ends: where `answer` cannot
block `SIGXFSZ`, it writes neither of its lines; behind a complete write
of `kestrike-owner unrecorded` and its newline to standard output, it
tries one diagnostic on standard error, which names the variable; and
where it cannot make its own handle of standard output, or the write on
that handle fails, it tries one diagnostic on standard error, which
states that error in the other's place. A build with a recorded
revision meets the first and the third end as well. Startup failures
retain their existing handling, and the caller returns `answer`'s
status, including 1 when its signal preparation or output fails.

It prints no format line. Its word `format-set` prints the whole
declared set, and the rule of 2026-12-24 on format lines is for a
shipped binary, which a lab build is not.

With another word after either option, or either option after another
word, neither `--version` nor `-V` changes dispatch: the entry chooses
the module and hands it the words as it does with no option among them.
A word of this program can open a device, and the meaning of a command
line that opens one does not turn on an option inside it.

One such command line can end otherwise than before all the same:
`start --config FILE -- PROGRAM -V`, where PROGRAM is this lab build by
its absolute path. `start` runs the program behind `--` with the words
behind it as that program's own command line, so that process gets `-V`
as its one word and answers it. `start` goes by that program's status,
as it does for every program of its caller: it puts the status and the
first line of the program's standard output into its `bind` line and,
behind that line and status 0, asks for the unit. Before this entry
that process refused the option at status 2. No word behind `--` is
scanned for an option, and this entry adds no such scan.

Reason: on a test host the owner is a lab build, and its two companions
of the same build, `kestrike-bind` and `kestrike-inspect`, state their
commit. The owner's existing digest and declared formats do not
themselves name its source commit, so an older owner that declares the
same formats can pass a formats-only comparison.

Each exception below holds only if three judges who wrote neither text
approve it. Until then the older sentence holds alone.

The older sentences of `docs/DECISIONS.md` that this entry meets stand
whole, each in its entry. Each quotation below is a paragraph of its own
between two quotation marks, as that file has it, with a line break
where that file has a blank.

The entry of 2026-12-26 on the word `format-set` opens with this
sentence:

"`kestrike-bind`, `kestrike-client`, `kestrike-soak`,
`kestrike-reconciler` and, in a lab build, `kestrike-owner` answer the
word `format-set` as `kestrike-inspect` does: each prints the set of
the entry of 2026-12-25 above on DECLARED-SET under the SHA-256 of the
file the kernel started and, once the program's startup is done, ends
0, and ends 2 with no set where it cannot read that file, 2 where the
set cannot be written, and 2 for a word behind it; `--version` or `-V`
among the words answers the version in the four production programs, in
the client ahead of `--` alone, and a lab build of `kestrike-owner`,
which has no version word, refuses `format-set -V` behind its lab line
with status 2; `kestrike-inspect formats listed` and `formats compare`
read files of such sets."

The sole `--version` and the sole `-V` of a lab build are an exception
to its clause on a lab build of `kestrike-owner`, and to nothing else in
it. The lab build still turns `format-set -V` down at status 2.

The entry of 2026-12-25 that opens "Each of the six binaries that
answer `--version`" says:

"`kestrike-owner` keeps the refusal that the entry of 2026-12-24 above
records."

The sole `--version` and the sole `-V` of a lab build are an exception
to it, and to nothing else in it.

The entry of 2026-12-24 on `kestrike-owner` opens with this sentence:

"`kestrike-owner` gives no version answer while an answer would name
the `kestrike` crate."

The sole `--version` and the sole `-V` of a lab build are an exception
to it, and to nothing else in it. Its ground is the default build's:
naming that crate would link the native libraries into a build that its
record holds to its refusal alone. A lab build links them already, and
its answer does name the crate.

The entry of 2026-12-17 that opens "A build of the kernel crate that
received the lab cfg `kestrike_lab` fails at the lab guard" says:

"Since later changes the line goes on with ` patches=` and a pair of
digests of the native patch set, a lab build collects its words and
sets the three write signals ignored ahead of the line, which still
stands ahead of any file, table, store or device, and it answers six
words, `init`, `reset`, `run`, `supervise` and `status` and, since the
entry of 2026-12-23 under "Device identity and attach" on the word
`format-set`, that word, and refuses every other invocation behind the
line at exit status 2, since a later change with a line of its own that
names the first five."

The sole `--version` and the sole `-V` of a lab build are an exception
to its clause on every other invocation, and to nothing else in it.
Every other command line that opens with none of the build's words
keeps status 2.

The same entry's sentence on what stays open runs over five clauses.
Its first clause, whole, to its semicolon:

"What stays open: an environment that carries both the cfg and the
marker compiles the lab owner, since the guard authenticates no setter;"

The four clauses behind that semicolon speak of flags that carry the
marker themselves, of the one target on which the guard compiles, of
the lab step's build directory and of the release, archive and publish
commands, and this entry touches none of them. This entry adds one
condition to the first clause, and changes nothing else in it: the
environment's `KESTRIKE_SOURCE_REVISION` is absent, empty or of the
revision form above. The condition on the build stands by itself: a
nonempty value of `KESTRIKE_SOURCE_REVISION` of another form fails the
lab build, whether or not anybody asks the program for its version.

The entry of 2026-12-23 that opens "The command line of
`kestrike-soak` takes the one word `format-set`" says:

"Two words print format rows, and both stay: `--version` states the
source revision and the formats a program itself reads or writes, for a
person; `format-set` states the digest of the executable and the whole
declared set in the exact lines the rollout's readers take, keyed by
the file the kernel runs; neither replaces the other."

It was written for the words of `kestrike-soak`. Where it binds each
program that answers the option, the rowless answer of the lab owner is
an exception to its clause on `--version`, and to nothing else in it.

This entry edits no earlier entry.

What it does not show: the revision is the builder's statement of the
source, and no part of the build holds it against a repository. The word
says which commit a build says it is of. It does not show that the bytes
came from that commit. The printed revision does not replace a build
record relating the source tree to the built executable, or a comparison
of that record's digest with the file that is to run.

What no case observes: the built program started with a version option.
The lab cases call the program's entry inside a child of their test
program. They hold its status and both streams over pipes of the
child's own, standard output as far as the standard library's buffer.
With the full device and with a pipe whose reader has gone in standard
output's place they hold what was read, the return and standard error,
the one stream that could be read, and no case starts the program over
either. A start with standard output
closed is not observed for this program: by the standard library's
code, the runtime opens the null device at a closed standard descriptor
ahead of `main`, so the write succeeds there and a recorded revision
ends at 0. The rule of `docs/agents/code-style.md` that a case starts a
program over `/dev/full`, a pipe whose reader has gone and a closed
descriptor is therefore not met for the lab owner. The entries of
2026-12-15 and 2026-12-17 give the lab cfg one setter, the lab step of
the `workspace` lane. Its test command builds the owner's target as a
test program and no owner program, and the lane's one start of the
built program reads its status and one line of its standard error.

A start that the native install's processor check ends ahead of `main`
is outside every status above: that check tries its own refusal on
standard error and exits with status 126, with no lab line and no
version line (`crates/spdk-sys/native/cpu.c`).

Five rows stay open behind this entry:

- No case starts the built program with a version option over the full
  device, over a pipe whose reader has gone or with standard output
  closed; the paragraph that opens "What no case observes" gives the
  rule.
- `answer` names no stream in the line of a failed write, where
  `docs/agents/code-style.md` asks for one line that names the stream:
  it tries one line of the program's name, `the version text: ` and the
  system's error for each of the eight programs that call it.
- The lab cases read the standard library's buffer of standard output
  behind an answer and not the C library's, so a byte that native code
  left in the C library's buffer of that stream is read by no case; in
  the part of the short write, and where a refusing stream stands in
  standard output's place, the standard library's buffer is not read
  either.
- Five lab cases remove their file at its size limit at their end
  alone, so a failing run of one leaves that file under the scratch
  root.
- Where the allocator gives no memory, the standard library ends the
  process ahead of every status of this entry, and no case holds that
  end.

Rejected as the only on-host answer: a SHA-256 read cannot name a
revision without the build record, and the new version answer does not
replace either that record or the comparison with the executable that
will run.
