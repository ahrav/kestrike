//! Runs the workspace suite as streams side by side behind one build step, then judges the selection that
//! run made, once, as one whole run.
//!
//! Usage: `suite-with-selection [CARGO-ARGUMENT...] [-- TEST-ARGUMENT...]`, and for Cargo's use alone
//! `suite-with-selection --test-program-runner FILE PROGRAM [ARGUMENT...]`, the runner's entry. A start
//! whose first word is `--test-program-runner` is Cargo's start of that entry: it runs no build, no
//! stream and no judge and prints no closing line, so it is no run of the suite.
//!
//! A caller runs this tool where it would run `cargo test --workspace --no-fail-fast`, from the checkout's
//! root, with the environment it would give that command: the tool changes no variable, so the target
//! directory, the profile and the toolchain are the caller's. Up to three `cargo test` calls then run
//! side by side, each under the caller's settings: `RUST_TEST_THREADS`, or a `--test-threads` word
//! behind `--`, holds for each test program, and Cargo runs up to three test programs at once where
//! one command runs one. The tool runs four steps in order, each Cargo call with the caller's standard
//! input:
//!
//! 1. The build step: `cargo test SELECTION --no-run` with the caller's words ahead of `--`, once for each
//!    of the two selections `-p kestrike-tools` and `--workspace --exclude kestrike-tools`, one after the
//!    other. Both calls write both of their streams to one file, and the tool copies what stands in that
//!    file to its standard output every tenth of a second while the step runs and once more when it has
//!    ended. Where the step's status is above 0, no stream starts and that status is the suite's.
//! 2. The streams, the rows of this table, side by side in the caller's one target directory:
//!
//!    | Stream | Its `cargo test` calls, one after the other |
//!    | --- | --- |
//!    | `tools` | `-p kestrike-tools --test tools` |
//!    | `library` | `-p kestrike-tools --lib`, then `-p kestrike-tools --doc` |
//!    | `others` | `--workspace --exclude kestrike-tools --tests`, then `--workspace --exclude kestrike-tools --exclude no-python --exclude unit-test-attribute --doc` |
//!
//!    Each call is `cargo test` with its row's words, `--no-fail-fast` and the caller's words, and writes
//!    both of its streams to its stream's file. A call that runs test programs finds them built by the
//!    build step where Cargo finds each unit of them fresh, which the tool does not check, and then
//!    builds no further test program, but for one package of this workspace: Cargo runs
//!    the index check of `no-python` on every build, so each call that selects that package, the last
//!    stream's `--tests` call and the second call of each listing, runs the check again and builds the
//!    package's test target, which holds no case, again. In a `--doc` call rustdoc compiles and runs the
//!    doc tests. A stream runs to its end whatever another's status. The suite's status is the first
//!    status above 0 among the streams in the table's order: Cargo's 101 where a test failed.
//! 3. The two listings, `-- --list` and `-- --list --ignored`. Each is `cargo test SELECTION` with the
//!    caller's words ahead of `--` and the listing's words behind it, once for each of the build step's
//!    two selections, both calls into one file. Where the build step ended 0, a listing reads the builds
//!    the streams ran and, where Cargo finds them fresh, builds no further test program, but for
//!    `no-python`'s as above; where the
//!    build step failed, no stream ran, and the listings run all the same: each listing call has
//!    Cargo build what Cargo finds unbuilt or stale of its selection when that call starts, which the
//!    tool does not check. The first listing's calls find unbuilt what the build step left so; the
//!    second listing's calls build what they still find unbuilt, which is nothing where Cargo finds
//!    the first listing's units fresh. A call whose build fails again ends above 0 and leaves unbuilt
//!    what Cargo had not built by then. rustdoc
//!    compiles a
//!    selection's doc tests each time it lists
//!    them. A listing gets none of the caller's words behind `--`: a filter on the run is then no
//!    filter on the listing, and the judge refuses the run for the tests it filtered out. A test filter
//!    ahead of `--` filters the listings as it filters the run, and the judge refuses that run too: each
//!    target's summary counts the tests a filter left out, and the judge takes no count but 0. A listing
//!    that ends above 0 is printed on standard error, the text of both of its calls.
//! 4. The selector's `run --cfg ordinary --arch ARCH`, judged in this process, once, over the two
//!    listings, the streams' files joined in the table's order in one file with the carried cancel and
//!    timeout markers behind them, and the suite's status, ARCH
//!    being what `uname -m` prints, which the tool starts behind the listings with the null device as
//!    its standard input. Once the judgment returns, the tool writes the judge's report to
//!    standard output as one line, and the judge's diagnostic lines to standard error; where the
//!    judge refuses its own words, as for an architecture that `uname -m` names and the judge does
//!    not know, it writes no report, and the closing line names its status. A listing holds
//!    the targets of `kestrike-tools` ahead of every other package's, which is not the order of one
//!    `cargo test --workspace`. Where every stream passes and the judge credits the run, its report
//!    equals one command's over the same listings and outcomes, and the closing line equals one
//!    command's where the two listings' statuses do too. A run that the judge refuses is refused
//!    under either order of its listings. Its report holds the targets that the judge had reached in
//!    the joined order, so it can differ from one command's; and where the run holds more than one
//!    cause of a refusal, the judge can name another of them first, with that cause's code, than it
//!    would for one command.
//!
//! The two calls of the build step, of a row and of a listing form a chain: the second call runs whatever
//! the first ended with, and the chain's status is the first of the two that is above 0.
//!
//! A package that no row names runs in the last stream, which selects by exclusion, so a new member
//! needs no row. `cargo test --doc` runs a library's doc tests whatever its `doctest` field says, so the
//! last stream's `--doc` call excludes by name each member whose library sets `doctest = false`, and
//! then runs the doc tests that `cargo test` runs with no target word. A new member needs no edit of
//! the tool unless its library sets that field: it then takes one `--exclude` with its name in that
//! call, the one place of the tool's code that holds those names; the texts and the cases that state
//! the call's words follow it. Until it stands there, the call prints a
//! summary for a target that no listing holds, and the judge refuses the run with its line on summaries
//! from unlisted targets; a case of the tool holds the names to the members' manifests. A test target of
//! `kestrike-tools` beside the three its rows name would run in no stream, and the judge refuses that
//! run as it refuses any target that a stream loses.
//!
//! A selection builds its dependencies with the features its own packages enable. The streams' test
//! programs are therefore built under two selections, `kestrike-tools` and every other package, where
//! `cargo test --workspace` builds them under one: a dependency to which the two selections give
//! different features is built once for each, and a stream's test program links the build of its own
//! selection. The last stream's `--doc` call selects fewer packages than the build step's second call.
//! It finds the build step's builds where taking the excluded members out together leaves each
//! package the call still builds with the features and the other build inputs it had. The two
//! members excluded today hold no `dependencies`, `dev-dependencies`, `build-dependencies`, `target`
//! or `features` table, and a case of the tool holds each member excluded there to that, an empty
//! table among them; a member that does not meet the condition and is excluded there would have packages built
//! again, under a third selection.
//!
//! Every call of a stream that starts test programs through Cargo, which is each but the two `--doc`
//! calls, carries one word more, ahead of the caller's words: `--config` with
//! `target."cfg(all())".runner=[BINARY,TOP,"suite-with-selection","--test-program-runner",FILE]`, BINARY
//! being this tools binary, TOP the top level it was given and FILE the stream's standard-error file,
//! each a TOML basic string. Cargo then starts each test program of the call through the runner's
//! entry, which makes FILE the program's standard error and replaces itself with the program, with the
//! program's environment, arguments and working directory as Cargo gave them; the module `runner`
//! states the entry. The text of such a call in its stream's file is therefore Cargo's two streams and
//! the test programs' standard output: its `Running` lines stand among the outcome lines in the order
//! of the writes, and what a test program, or a process that inherits its standard error, writes to
//! standard error stands in FILE, each program's from a line's start as FILE stands when the entry
//! looks at it: the entry ends with a line feed a last line that an earlier program left open
//! there. It looks at FILE's last bytes once, so a process that an earlier program left running
//! can still write to FILE behind that look, ahead of the program's first byte or among the
//! program's bytes: a piece that it leaves with no line end stands on one line with what is
//! written next. libtest writes an outcome's word and its line end in two writes, and a
//! line written between the two into the same file leaves an outcome that the judge cannot read, so the
//! judge would refuse a sound run. Of what stands in FILE the judge still reads one kind of line. Under
//! one command, a cancel or timeout marker that a test program writes to standard error stands in the
//! run's text, and the judge refuses the run for it: the workflow runner's `##[error]` line that holds
//! `was canceled` or `timed out`, a line that holds `(signal: N, SIGKILL` or `(signal: N, SIGTERM`, and
//! the lines `Killed` and `Terminated`. The tool's run is refused for such a line as well. Behind the last stream's text it
//! appends to the judge's text each line of the standard-error sections it printed that the selector's
//! reader of a run refuses, alone, as such a marker. It reads the sections for this as the judge reads
//! its input, through the selector's own reader of an input: a carriage return ends a line, and a
//! control sequence of the form that reader takes out, the form of Cargo's colors, is taken out
//! ahead of the parser. Other terminal formatting stays in the line, for the tool and for the judge
//! alike: it hides a marker that has to start its line or to be the whole line, as `##[error]`,
//! `Killed` and `Terminated` have to, and a line that holds `(signal: N, SIGKILL` or
//! `(signal: N, SIGTERM` behind it is still found, with one exception. A line that the
//! selector's parser reads as Cargo's `Running` header of a target, once the control sequences
//! are out of it and the space around it is off, is no marker, whatever signal text its path
//! holds, and the tool does not carry it: the parser reads a line as a header ahead of its look
//! for a marker. It reads as that header the word `Running`, then `unittests` or not, then one
//! word that holds no space, and behind one space a path in parentheses that ends the line,
//! whose part behind its last slash holds no parenthesis. A `Running` line of another form, as
//! one whose source holds a space, is no header to the parser: it is read for a marker as every
//! other line, and the tool carries it where it holds such a signal text. Ahead of that reader
//! the tool does one thing that
//! the judge does not do for a run's text: it reads each byte sequence of a standard-error line
//! that is no UTF-8 text as the replacement character, where the judge refuses a text that holds
//! such bytes. A line is
//! cut at the line breaks that reader
//! knows and stands in the judge's text as a line of its own, without its control sequences and without
//! the space around it, and with the replacement character in the place of an escape character that
//! the reader's one pass left, so that the judge's reader, which reads the line again, leaves it as
//! it stands. The judge
//! then refuses the run with its line on the marker, and the suite's status and the listings' stay as
//! they were. No other byte of FILE reaches the judge. A marker is carried where a line of FILE
//! matches the marker rule by itself, cut at FILE's own line ends: the tool keeps no order between a
//! test program's writes to its two streams, and that order can give another verdict than one
//! command's in either direction, a refusal for a marker that stood glued to standard output's bytes
//! in one command's text, and a credit where a line end of standard output made the marker a line
//! of its own there. A `--doc` call carries no such word: rustdoc
//! starts each doc test
//! itself and captures both of its streams, and under a runner it would run a crate's doc tests in one
//! process. The tool reads no Cargo configuration. Beside the word, a runner that the caller declares
//! under another `cfg` key that holds for the target is Cargo's refusal, status 101, at the stream's
//! call, behind the build step. A runner that the caller keys by the target triple, in a configuration
//! file or in `CARGO_TARGET_<TRIPLE>_RUNNER`, or declares under the word's own key in a `--config` word,
//! takes the word's place with no line. A run under such a runner is a judgment of the output and the
//! status that runner hands Cargo: where it hands a test program its two streams on, the
//! stream's file then holds the test programs' standard error too, which can make the judge refuse a
//! sound run; the tool checks nothing of what such a runner does. A process that inherits a test
//! program's standard output
//! writes into the stream's file, under a caller's runner as far as that runner hands the stream on. The runner word names the tools binary by its path,
//! and Cargo reads that path at each start of a test program, so the binary stands at its path until
//! the last test program of a run has started: where it is removed or cannot run by then, the start
//! fails and Cargo's call ends above 0, and where another build stands there, that build's entry runs.
//!
//! The tool hands its caller's words on: those ahead of `--` to every Cargo call, and `--` with those
//! behind it to the streams' calls. A word that selects a package, in one of Cargo's five spellings
//! (`-p NAME`, `-pNAME`, `-p=NAME`, `--package NAME`, `--package=NAME`), goes to the calls that hold
//! `--workspace` and to no other; a `-p` or `--package` ahead of a word that starts with `-` takes no
//! name. Beside `--workspace --exclude` Cargo neither narrows its selection by such a word nor checks
//! it, so the run is the whole suite whatever package the word names. Every other word reaches every
//! call, and a word that Cargo refuses or that changes what a call runs ends at Cargo's status or at
//! the judge's. `--exclude NAME`, which Cargo takes beside `--workspace` alone, and a `--features` word
//! that names another member's feature end the build step's first call at Cargo's refusal. A `p`
//! behind other short flags in one word, as in `-vp NAME`, is none of the five spellings: the word
//! reaches every call and ends at Cargo's status or at the judge's, as where it adds NAME's package
//! to the calls of `-p kestrike-tools` and two streams then run that package's tests.
//!
//! Standard output holds the build step's output; then, for each stream in the table's order, the
//! stream's file whole and behind it the stream's standard-error file whole; then the judge's report,
//! where the judge wrote one.
//! No stream's text stands inside another's. The tool copies the first stream's file as it is
//! written, as it copies the build step's. A later stream's file follows from its start once every
//! stream ahead of it has ended, and is copied as it is written from then on. A stream's text ends
//! where its file ended when the tool's last copy of it began: the first copy of a pass that began
//! once the tool had read the end of the stream's last call. What a process that outlives that call
//! writes into the file behind that end is neither printed nor
//! judged, and each copy stops at the file's end as it stood when the copy began. Where a stream
//! that is not the last has ended, and its text holds a byte and ends at no line feed, the tool
//! writes one line feed behind it, on standard output and in the judge's text alike and ahead of the
//! stream's standard-error section, so the next stream's first line starts at a line's start; the
//! joins between the calls of one stream and the joins inside each listing's file stay as the calls
//! wrote them, and a call's open last line there stands on one line with the next call's first
//! bytes. A run in which a call of a stream or of a listing ended inside a line is not judged. Where
//! such a call has ended, the last of its stream or listing or not, and the file that the calls of its
//! stream or listing share holds a byte and its
//! last byte is no line feed, bytes that the call wrote can be missing there, and the lines that are
//! left can read as those of another run. The tool runs every call all the same and prints each
//! stream's text, starts no judge and writes no report. Ahead of its closing line it writes one line on
//! standard error for each such call, which names the stream or the listing, the call by its place and
//! the file. The build step's two calls, which the judge does not read, are looked at by
//! nothing. A process that an ended call
//! left running and that holds the file can still write behind the tool's look at the last byte. Where a
//! stream's
//! standard-error file holds a byte, the tool writes ahead of it one line of its own,
//! `suite-with-selection: what the test programs of the stream NAME wrote to standard error, apart from
//! the judged text:`, and ends the section at a line end, which it adds where the file's last byte is
//! none. For a file that holds no byte it writes nothing. The section follows the stream's text once
//! the stream has ended, so what a test program writes to standard error is not printed while the
//! program runs. A stop or a fault ends the tool with what it had printed: the text of a stream it had
//! not reached, and each standard-error section it had not written, go with the work directory. The
//! tool copies each file to its streams 65,536 bytes at a time, so the copy's memory does not grow with
//! what the suite prints; for the markers it holds one line of a standard-error file at a time, in
//! two copies at most, a
//! line being what stands between two line breaks of the selector's reader. It writes each marker it
//! finds to a work file of their own and copies that file to the judge's text behind the last stream's
//! text, by the same pieces, so what it holds follows neither the markers' count nor their bytes. The
//! judge, in this process, then reads the joined text and the two listings
//! whole, each within the selector's bound on a file it reads.
//!
//! Behind the judge's lines the tool writes one line on standard error that names the four statuses and
//! the status they give, `exit N`. A status is a command's exit status, or 128 plus the number of the
//! signal that ended it. N is the first of the four that is nonzero, in the order the suite, the listing,
//! the ignored listing and the judge, and 0 where each is 0: a failed suite gives the suite's status
//! whatever the judge says, and a suite that passed gives a nonzero status where a listing failed or the
//! judge refused or could not judge. Where a call of a stream or of a listing ended inside a line and no judge
//! ran, the line holds `gave no verdict` in the place of the fourth status, which counts as 4, the one
//! with which the judge refuses a run. The tool ends with N where it then removes its directory.
//!
//! The tool's files stand in a directory that the tool makes under `TMPDIR`, or under `/tmp` where
//! `TMPDIR` is unset or empty: the build step's `build.txt`; each stream's file and standard-error file,
//! `tools.txt` and `tools.err` for the first; `arch.txt`, what `uname -m` prints; `run.txt`, the judge's text, which the tool makes ahead of
//! the build step and to which it appends each piece of a stream's file behind the write that prints
//! it, so the judge reads the bytes that standard output holds for the streams, and behind them the
//! cancel and timeout markers of the standard-error sections; `markers.txt`, those markers as the
//! judge's text takes them, until the last stream's text stands there; and the listings
//! `list.txt` and `ignored.txt`. The tool makes each file once, under a name that holds no entry: an
//! entry that stands at a work file's name, a link among them, is a fault, and the tool neither follows
//! nor cuts it. It reads each file it prints through the descriptor it made the file with, by that
//! descriptor's entry under `/proc/thread-self/fd` and not by the
//! name; the judge reads its three files by their names. It takes a relative `TMPDIR` from its working
//! directory and resolves the links of the parent's path, since
//! the runner word names a file there to programs that Cargo starts in another directory. A parent
//! whose path does not resolve, and one whose resolved path a lookup finds to be another directory
//! than a lookup of the spelling finds, by device and inode, is refused with one line and exit 1,
//! having started no command. It makes each
//! stream's standard-error file before it starts a stream, and removes the directory before it ends. A
//! removal that fails ends the tool 1 behind a line that names the directory and the error. That line
//! stands behind the line of the four statuses, which the tool wrote ahead of the removal, so a run
//! whose statuses are each 0 then ends 1 with `exit 0` in its second to last line. The tool
//! reaches its files by their names under that parent, so before it makes its directory it judges the
//! parent, as [`refused`] states: the parent's owner is the tool's effective user or root, and where its
//! group or other users can write it, it is sticky. Under such a parent the tool's user and root alone
//! can rename the tool's directory. The tool refuses another parent with one line and exit 1, having
//! started no command. It trusts the directories above the parent, and a link at the parent's own name
//! is judged by the directory it names. It takes the owner's id as the kernel reports it in the tool's
//! own user namespace, and it does not read how the parent's file system is mounted: an owner that a
//! user namespace or an ID-mapped mount shows as the tool's user or as root passes as that user. A
//! caller whose user is the kernel's overflow id reads every user with no mapping as itself, so the tool
//! refuses it ahead of that judgment with one line and exit 1, having started no command and made no
//! directory, and so it does where it cannot tell, as [`runner::caller_refusal`] states. The
//! runner word holds the paths of the tools binary, of the top level and of the work directory as text:
//! where one of them is no UTF-8 text, the tool ends 1 with one line ahead of the build step, having
//! started no command, and removes the directory.
//!
//! The tool starts children and reads their exits, so it refuses a start with SIGCHLD ignored or set to
//! `SA_NOCLDWAIT`, under which the kernel reaps each child and every wait fails: one line and exit 1.
//! The tool is the one waiter of each command it starts, the Cargo calls and `uname`, so a command's
//! process id names that command
//! until the tool's look reads its end. The tool sends a command a stop signal or the fault's SIGTERM
//! at three points alone, each
//! ahead of a look that has not yet read the command's end: a stop signal at the head of a pass over the
//! commands that run, ahead of that pass's look at the command; SIGTERM behind a fault, ahead of the
//! first look of the wait for the command; and in that wait the first stop signal that the tool has
//! recorded, where its number is not SIGTERM's and it has not gone to the command, ahead of the
//! wait's
//! next look. Where a look at a command fails, the tool sends that command nothing further
//! and does not wait for it, since its process id may by then name another process; a signal sent ahead
//! of that look stays sent. One look fails with the command still the tool's to end: a look that reads
//! a wait status which is no end, as the kernel reports the stop of a command that asked to be traced
//! to its parent. Behind that look, and at no other point, the tool sends a fourth signal: it sends
//! that command SIGKILL by its id and takes the fault's road. It keeps the command and never blocks in
//! a wait for it: in the wait behind the fault it looks at the command as at every other, so each
//! other command gets its SIGTERM and a stop signal reaches it meanwhile. The kernel reports the
//! command's end only once each of its other threads that the tool traces has been waited for, so each
//! look asks for those threads too, by the ids that `/proc` lists. The command gets no further signal.
//! Where the kernel refuses that SIGKILL, the tool waits for the command all the same and ends once
//! the command ends by another cause; it sets no bound of its own on that wait, and a caller that
//! needs one keeps a time limit of its own. In a pass the fault's line gives the command's wait status
//! and says whether the tool killed the command.
//! Where the kernel refuses a stop signal, the fault's SIGTERM or that SIGKILL, the tool
//! writes one line on standard error that names the signal, the command and the error, does not
//! make that send again, and waits for the command as before. The fault's SIGTERM is a send of its
//! own: it goes to each command that still runs, also to one that a stop signal of that number
//! went to or was refused for, with a line of its own where the kernel refuses it.
//! The tool catches SIGXFSZ, ahead of the stop signals' handlers, so a write
//! past the caller's file size limit is a write that fails, with the end stated below. Where it cannot
//! catch the signal, it ends 1 and writes no line: that write could end the tool by the signal.
//!
//! On
//! SIGTERM, SIGINT or SIGHUP it sends that signal once to each command that runs, or to each command it
//! starts next where none runs, starts no further call of a chain once it has read the stop, waits for
//! each command, removes the
//! directory and ends with 128 plus the signal's number. A stop that the tool reads ahead of the
//! report's first write leaves no report; one that it reads while it writes the report leaves the part
//! it had written. It signals the children it has
//! not yet reaped and no other process:
//! a test binary that outlives a stopped Cargo is left to the caller, as it is when the caller stops a
//! plain `cargo test`. The runner's entry makes no file: a start of it that finds no file at its
//! file's name, as behind the removal of the directory, starts no program, and neither does one that
//! finds at the directory's name a link, a directory of another user, or a directory that its group
//! or other users can write.
//! An entry that opened its file ahead of the removal starts its program. So does one that finds a
//! directory of the tool's user at the directory's name, which neither its group nor other users
//! can write, and in it a regular file of the tool's user with one name under its file's name. The
//! entry's checks so bind a test program's standard error to the stream's file against a link and
//! against another user's entry alone: the binding holds against no writer of the same user or of
//! root, which can put another file at that name and can write the streams' files themselves. The
//! entry takes an owner's id as the kernel reports it in its own user namespace, as the tool does for
//! the parent: an owner that a user namespace or an ID-mapped mount shows as the entry's user passes
//! as that user. It refuses a caller whose user is the kernel's overflow id, as the tool does.
//!
//! A caller that has stopped reading does not hold a stop back where the stream is a pipe. The tool
//! writes a pipe through a second open of it that does not block, which it makes once for each of its
//! two streams, and the caller's descriptor keeps its mode: a write to a full pipe fails at once,
//! whoever filled it. The tool writes in
//! pieces of at most `PIPE_BUF` bytes, each once `poll` reports that the stream takes data, and waits
//! again where the pipe then takes none. It looks for a stop signal ahead of each piece and every 20 ms
//! while the stream takes none, through the crate's [`writable`](crate::stream::writable). Where it can
//! make no second open, as for a stream that is no pipe, it writes the caller's descriptor itself, and
//! another writer that fills the stream between the `poll` and the `write` can hold the write until
//! the stream's reader drains it; a stop signal that arrives during such a write is read when the
//! write returns. A stop gives up
//! what is left to write: it reaches the commands that run as above, and where it arrives behind the last
//! command it ends the tool the same way. The tool reads the stop record at three places alone: a
//! pass over the commands that run, a write, and the wait behind a fault. A caller that has stopped
//! reading does hold the run back: the one loop that looks at the calls also writes, so while a write
//! waits for the caller the tool reads no call's end and starts no chain's next call. A stop that
//! arrives behind the tool's last write, while it
//! removes its directory, changes nothing: the commands have ended and their line is written, and
//! the tool ends with the status that line names. A stream that reports an error or a hang-up, a `poll`
//! that fails, and a stream opened for reading alone do not wait: the write that follows fails, with the
//! end stated below.
//!
//! The one line of a refusal, of a stop, of a fault and of a failed removal is written to standard error
//! in pieces of at most `PIPE_BUF` bytes, each where the stream takes data at once. Where it takes none,
//! the rest of the line is dropped and the tool's exit status alone states the end. The line of a
//! signal that the kernel refused is written the same way, while commands run.
//!
//! A fault ends the tool 1 behind a line that names it: a write that fails, as one does when the caller
//! has closed standard output, a command that cannot be started, a look at a command that fails, a file
//! of the work directory that cannot be made, read, written or shared with a command, a work file's
//! name that holds an entry, a
//! tools binary whose path the system does not name, a tools binary, a top level or a work directory
//! whose path is no UTF-8 text, a line of a standard-error file of more bytes than the selector's
//! reader takes of an input, which the tool does not read as a line with no marker, a line there
//! being what stands between two line breaks that the reader knows, U+0085, U+2028 and U+2029
//! in their whole UTF-8 forms among them, and
//! held to the bound also as it reads once decoded, and a `uname`
//! whose output is no UTF-8
//! text or holds more than 256 bytes, behind which the tool starts no judge. The tool first sends
//! SIGTERM to each command that
//! runs, waits for each and removes the directory. In that wait the first stop signal that the tool
//! has recorded goes once to each command the tool still waits for, where its number is not
//! SIGTERM's and it has not gone to that command: a SIGINT or a SIGHUP that is the first stop
//! signal the tool records, where it arrives during the wait or arrived ahead of the fault and no
//! pass had sent it. The tool's record keeps the first stop signal alone, so
//! a stop signal that arrives behind another, a SIGINT behind a SIGTERM among them, goes to no
//! command. The tool ends 1 behind the fault's
//! line all the same.
//!
//! The judgment is a caller's own and credits no record: only a lane's receipt does, and the tool writes
//! none. Here a process of the suite holds a descriptor of its stream's file and the listings stand
//! behind the run, where `scripts/rust-lane.sh workspace` judges its listings ahead of the suite and
//! copies the suite's output through a pipe of its own.
//!
//! The tool runs on Linux. On another target `run` writes that to standard error and returns 2.

pub const NAME: &str = "suite-with-selection";

#[cfg(target_os = "linux")]
mod calls;
#[cfg(target_os = "linux")]
mod runner;
#[cfg(all(test, target_os = "linux"))]
mod tests;

#[cfg(target_os = "linux")]
pub use linux::{refused, run};

#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{OsStr, OsString};
    use std::fs::{self, File, Metadata};
    use std::io::{self, BufWriter, Read, Seek, Write};
    use std::ops::Range;
    use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
    use std::os::unix::fs::{FileExt, MetadataExt};
    use std::os::unix::process::ExitStatusExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, ExitStatus, Stdio};
    use std::slice::IterMut;
    use std::sync::OnceLock;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::NAME;
    use super::calls::{self, STREAMS, Words};
    use super::runner;
    use crate::ownership::SHARED;
    use crate::process::{INTERRUPT, Interrupted, install_handlers, refuse_ignored_sigchld};
    use crate::selector::{Line, READ_BYTES};
    use crate::stream::{catch_file_size_signal, writable};
    use crate::temp_dir::make_temp_dir;
    use crate::text::strip_str;
    use crate::tla_check::command::open_pipe;

    /// The sticky bit of a directory's mode, under which an entry is renamed or removed by its own owner,
    /// by the directory's owner and by root alone.
    const STICKY: u32 = 0o1000;

    /// The descriptors of the caller's two streams.
    const OUT: libc::c_int = 1;
    const ERR: libc::c_int = 2;
    /// The most bytes of a file that the tool holds at once while it copies the file to a stream.
    const PIECE: usize = 1 << 16;
    /// The time between two looks at the files of the commands that run and at the stop record.
    const TICK: Duration = Duration::from_millis(100);
    /// The pause between two polls of the commands that run inside one [`TICK`].
    const PAUSE: Duration = Duration::from_millis(5);
    const PREFIX: &str = "suite-with-selection.";

    /// Why the tool ends ahead of its last line.
    #[derive(Debug)]
    pub(super) enum End {
        /// A stop signal arrived, and each command that ran then has ended or no command ran.
        Stop(i32),
        /// A write to a caller's stream failed; a command did not start, or the look at a running command
        /// failed; `uname` printed no UTF-8 text or more than the tool takes of it; the system did not
        /// name the tools binary; the path of
        /// the tools binary, of the top level or of the work directory is no UTF-8 text; a work file's
        /// name held an entry; a line of a standard-error file held more bytes than the selector's
        /// reader takes of an input; or a file of the work directory could not be made, opened, read,
        /// written or shared with a command.
        /// The text is the tool's line without its name.
        Fault(String),
    }

    /// The exit status of a command whose wait status is `status`: its code, 128 plus the number of the
    /// signal that ended it, or `None` for a status that is no end, as of a command that stopped.
    pub(super) fn status_of(status: ExitStatus) -> Option<i32> {
        status
            .code()
            .or_else(|| status.signal().map(|signal| 128 + signal))
    }

    /// Sends `signal` to `child` by its process id and returns the kernel's answer: an error where
    /// the kernel took no signal for that id. The id names `child`, and no other process, while
    /// the child stands unreaped, which `send` does not check: its caller holds two things, from
    /// ahead of the child's start to this call. No wait has read the child's end, the calling
    /// process being the child's one waiter. And the kernel does not reap the process's children
    /// by itself, as it does under an ignored SIGCHLD or one set with `SA_NOCLDWAIT`. [`run_tool`]
    /// refuses a start under either, through [`refuse_ignored_sigchld`], ahead of its first
    /// command, and no code of the tool sets a disposition of SIGCHLD.
    pub(super) fn send(child: &Child, signal: i32) -> io::Result<()> {
        let pid = libc::pid_t::try_from(child.id()).map_err(io::Error::other)?;
        // SAFETY: `kill` reads its two arguments by value. That `pid` names `child` at the call
        // rests on two premises, which the caller holds and this function does not check: no
        // wait has read the child's end, this process being its one waiter, and the kernel does
        // not reap this process's children by itself, as it does under an ignored SIGCHLD or one
        // set with `SA_NOCLDWAIT`.
        match unsafe { libc::kill(pid, signal) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// Sends `signal` to `child`, the call of `program` that runs, through `send`, which is [`send`] in
    /// a run of the tool, writes one
    /// line to standard error where the kernel refuses the send, and returns whether it took it. The caller records a stop signal as
    /// sent either way, so a refused stop is said once and is not tried again as the stop; the
    /// fault's SIGTERM is a send of its own, made whatever went to the call ahead of it. The tool
    /// waits for the call as it does behind a send that the kernel took. The line is written while
    /// calls run, and the write ends nothing of the tool's reading of the stop record: the next
    /// pass or the fault's wait reads the record again. The record keeps the first stop signal
    /// alone, so a stop signal that arrives during the write is read there only where it is the
    /// first that the tool records. It can be that during the line of a refused SIGTERM of the
    /// fault. The line of a refused stop signal is written behind the stop it names, and a stop
    /// signal that arrives during it is read by no step and goes to no call.
    fn signalled(
        child: &Child,
        signal: i32,
        program: &str,
        send: &impl Fn(&Child, i32) -> io::Result<()>,
    ) -> bool {
        let sent = send(child, signal);
        if let Err(error) = &sent {
            say(&format!(
                "{NAME}: cannot send signal {signal} to {program}: {error}\n"
            ));
        }
        sent.is_ok()
    }

    /// The file that the calls of one stream or of one listing share, where the tool looks behind each
    /// call's end for a line that the call left open.
    pub(super) struct Shared {
        /// What the calls write, as a line names it: a stream by its name, or a listing.
        name: String,
        /// A reader of the file, whose own position [`Shared::look`] does not move.
        written: File,
        path: PathBuf,
        /// The place of each call in the chain, from 1, behind whose end the file ended inside a line.
        open: Vec<usize>,
    }

    impl Shared {
        /// Keeps the place `call` of the call that has ended where the file holds a byte and the last is no
        /// line feed. It writes nothing into the file.
        fn look(&mut self, call: usize) -> Result<(), End> {
            let open = || -> io::Result<bool> {
                let Some(last) = self.written.metadata()?.len().checked_sub(1) else {
                    return Ok(false);
                };
                let mut byte = [0];
                self.written.read_exact_at(&mut byte, last)?;
                Ok(byte != *b"\n")
            };
            let open = open().map_err(|error| {
                End::Fault(format!("cannot read {}: {error}", self.path.display()))
            })?;
            if open {
                self.open.push(call);
            }
            Ok(())
        }

        /// One line for each call that [`Shared::look`] kept.
        fn said(&self) -> impl Iterator<Item = String> {
            self.open.iter().map(|call| {
                format!(
                    "{NAME}: call {call} of the {} ended inside a line of {}: bytes can be missing there, \
                     so the run is not judged\n",
                    self.name,
                    self.path.display()
                )
            })
        }
    }

    /// The calls of one chain in their order, with the file they share where a line that one of them
    /// leaves open is looked for behind its end.
    pub(super) type Chain = (Vec<Command>, Option<Shared>);

    /// The lines of [`Shared::said`] over `chains`, in their order.
    fn torn(chains: &[Chain]) -> Vec<String> {
        chains
            .iter()
            .filter_map(|(_, shared)| shared.as_ref())
            .flat_map(Shared::said)
            .collect()
    }

    /// The call of a chain that runs, with whether a stop signal has gone to it and whether the tool
    /// has read a stop of it that is no end, behind which it only waits for the call's end.
    struct Call {
        child: Child,
        sent: bool,
        halted: bool,
    }

    /// One chain of calls while [`ended`] runs it: the calls still to start, the file in which an open
    /// last line is looked for behind each call's end, how many calls have started, the program of the call
    /// started last, the call that runs, and the first status
    /// above 0 of the calls that have ended.
    struct Running<'c> {
        left: IterMut<'c, Command>,
        shared: Option<&'c mut Shared>,
        started: usize,
        program: String,
        call: Option<Call>,
        status: i32,
    }

    impl Running<'_> {
        /// Looks through [`Shared::look`] at what the call that has ended left, the chain's last call
        /// among them, and starts the chain's next call where one is left. The file of a first call
        /// holds no byte.
        fn start(&mut self) -> Result<(), End> {
            if let Some(shared) = &mut self.shared {
                shared.look(self.started)?;
            }
            if let Some(call) = self.left.next() {
                self.started += 1;
                self.program = call.get_program().to_string_lossy().into_owned();
                let child = call.spawn().map_err(|error| {
                    End::Fault(format!("cannot start {}: {error}", self.program))
                })?;
                self.call = Some(Call {
                    child,
                    sent: false,
                    halted: false,
                });
            }
            Ok(())
        }

        /// Sends the call that runs the stop signal `stopped`, where one stands recorded and none has
        /// gone to that call, through `send`, and then looks whether the call has ended, with no wait:
        /// its status where it has, and
        /// `None` where it runs or the chain holds no call. A call that has ended, and a call whose
        /// look failed, leaves the chain: the failed look leaves the child's state unknown, and where
        /// the kernel has reaped it, its id may name another process, so nothing is sent to it behind
        /// that look. A stop signal that this look sent went out ahead of it; one that the kernel
        /// refused is recorded as sent all the same, behind one line, as [`signalled`] states.
        ///
        /// A look that reads a wait status which is no end is a failed look whose call stays. The
        /// kernel reports such a status to the tool's wait for a command that asked to be traced, whose
        /// stops are its parent's to read. The look sends that call SIGKILL by its id, which names it
        /// still, since a stop is read and no end, and returns the error with no wait for the end. A
        /// kill that the kernel refuses is said in one line, as every refused signal. Each later look
        /// at the call sends nothing and asks [`collected`] for the call's end: the standard library
        /// keeps the first status its wait returns as the child's end and waits no further. The call
        /// leaves the chain once that end is read or the question fails.
        fn look(
            &mut self,
            stopped: Option<i32>,
            send: &impl Fn(&Child, i32) -> io::Result<()>,
        ) -> io::Result<Option<i32>> {
            let Some(call) = &mut self.call else {
                return Ok(None);
            };
            if call.halted {
                if !matches!(collected(&call.child), Ok(false)) {
                    self.call = None;
                }
                return Ok(None);
            }
            if let (Some(signal), false) = (stopped, call.sent) {
                signalled(&call.child, signal, &self.program, send);
                call.sent = true;
            }
            let looked = match call.child.try_wait() {
                Ok(Some(status)) => match status_of(status) {
                    Some(status) => Ok(Some(status)),
                    None => {
                        call.halted = true;
                        let killed = signalled(&call.child, libc::SIGKILL, &self.program, send);
                        return Err(io::Error::other(format!(
                            "its wait status {:#x} is no end, as of a command that stopped under a \
                             trace; the tool {}",
                            status.into_raw(),
                            if killed {
                                "killed it and read its end"
                            } else {
                                "could not kill it, and waited for its end"
                            }
                        )));
                    }
                },
                Ok(None) => return Ok(None),
                Err(error) => Err(error),
            };
            self.call = None;
            looked
        }
    }

    /// Whether the command `child`, which stopped under a trace, has ended, by a look that does not
    /// wait. The kernel reports the end of a command's first thread only once each other thread that
    /// the tool traces has been waited for, by that thread's own id, so the look asks for each thread
    /// that `/proc` lists of the command and then for the command. A thread that the tool does not
    /// trace is none that it can wait for, and that answer is passed over. The command's id names it
    /// until this look reads its end, by the two premises of [`send`], which nothing here checks: the
    /// tool is the command's one waiter, and the kernel does not reap the tool's children by itself.
    fn collected(child: &Child) -> io::Result<bool> {
        // Whether the process or the thread `id` has ended, with its end read where it has.
        let ended = |id: libc::pid_t| {
            let mut status = 0;
            // SAFETY: `waitpid` writes one status through the pointer, which names a live `c_int`,
            // and returns at once under `WNOHANG`. `__WALL` lets it answer for a traced thread.
            match unsafe { libc::waitpid(id, &raw mut status, libc::WNOHANG | libc::__WALL) } {
                -1 => Err(io::Error::last_os_error()),
                0 => Ok(false),
                _ => Ok(libc::WIFEXITED(status) || libc::WIFSIGNALED(status)),
            }
        };
        let command = libc::pid_t::try_from(child.id()).map_err(io::Error::other)?;
        for thread in fs::read_dir(format!("/proc/{command}/task"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let id = thread.file_name().to_str().and_then(|id| id.parse().ok());
            if let Some(id) = id.filter(|&id| id != command) {
                let _ = ended(id);
            }
        }
        ended(command)
    }

    /// `ended` runs the chains of `chains` side by side, the calls of one chain one after the other,
    /// calling `waiting` every [`TICK`] while a call runs with which chains are over, and returns each
    /// chain's status: the first status above 0 of its calls in their order, and 0 where each ended 0. A
    /// call starts whatever the call ahead of it in its chain ended with, and where the chain comes with
    /// the file its calls share, a line that a call left open there is noted in the chain's [`Shared`]
    /// once the call's end is read, ahead of the next call's start and behind the chain's last call
    /// alike. The first stop signal to arrive
    /// is sent once to each call that runs, no chain starts a further call once the stop is read, and
    /// [`End::Stop`] is returned when each of those calls has ended. Where `waiting` returns a fault, a
    /// call does not start, that file cannot be read or a look at a call fails, each call that
    /// runs is sent SIGTERM and waited for ahead of the fault. In that wait the first stop signal that
    /// stands recorded, where its number
    /// is not SIGTERM's, goes once to each call that the wait has not yet read the end of and that
    /// has not been sent it. The record keeps the first stop signal alone, so a stop signal that
    /// arrives behind another goes to no call. The fault stays what `ended` returns.
    ///
    /// Each stop signal and the fault's SIGTERM goes out ahead of a look that has not read the call's
    /// end, at three points: the stop
    /// signal at the head of a pass, ahead of that pass's look at the call; SIGTERM ahead of the first
    /// look behind a fault; and the recorded stop signal ahead of a look of that wait, its first
    /// among them. The
    /// calling process is
    /// each call's one waiter, and the kernel reaps none of its children by itself, which
    /// [`run_tool`] holds by its refusal of a start with SIGCHLD ignored or set with
    /// `SA_NOCLDWAIT` and `ended` does not check, so a call's id names it at each. A call
    /// whose look failed is sent nothing further and is not waited for, but for the look that reads a
    /// status which is no end: that look sends the call SIGKILL, and the wait behind the fault looks at
    /// the call until its end is read, with no look that blocks, so every other call gets its SIGTERM and
    /// a stop signal reaches it meanwhile. Where the kernel refuses that SIGKILL, the call is waited for
    /// all the same, and `ended` returns once the call ends by another cause: it sets no bound of its
    /// own. In the wait behind a fault the error of a look is dropped. A stop signal, a SIGKILL or
    /// a SIGTERM of the fault that the kernel
    /// refuses is said in one line and counts as sent: that send is not tried again, and the call is
    /// waited for as before. The fault's SIGTERM goes to each call that runs, whatever stop signal
    /// went to it or was refused, but for the call that SIGKILL went to.
    pub(super) fn ended(
        chains: &mut [Chain],
        waiting: impl FnMut(&[bool]) -> Result<(), End>,
    ) -> Result<Vec<i32>, End> {
        ended_by(chains, waiting, send)
    }

    /// [`ended`] with `send` as the sender of each signal.
    pub(super) fn ended_by(
        chains: &mut [Chain],
        mut waiting: impl FnMut(&[bool]) -> Result<(), End>,
        send: impl Fn(&Child, i32) -> io::Result<()>,
    ) -> Result<Vec<i32>, End> {
        let mut running: Vec<Running<'_>> = chains
            .iter_mut()
            .map(|(calls, shared)| Running {
                left: calls.iter_mut(),
                shared: shared.as_mut(),
                started: 0,
                program: String::new(),
                call: None,
                status: 0,
            })
            .collect();
        let passed = passes(&mut running, &mut waiting, &send);
        if let Err(End::Fault(_)) = &passed {
            for chain in &running {
                if let Some(call) = chain.call.as_ref().filter(|call| !call.halted) {
                    signalled(&call.child, libc::SIGTERM, &chain.program, &send);
                }
            }
            while running.iter().any(|chain| chain.call.is_some()) {
                // The record's first stop signal goes to each call that has not been sent it. Each
                // call has its SIGTERM, so a stop of that number is not sent a second time.
                let stopped = INTERRUPT
                    .recorded()
                    .filter(|&signal| signal != libc::SIGTERM);
                for chain in &mut running {
                    let _ = chain.look(stopped, &send);
                }
                thread::sleep(PAUSE);
            }
        }
        passed.map(|()| running.iter().map(|chain| chain.status).collect())
    }

    /// Starts each chain of `running` and looks at the calls that run until every chain is over, as
    /// [`ended`] states. A chain is over once a call of it has ended and no further one has started:
    /// its calls are spent, or a stop signal stands recorded. The stop record is read at the head of
    /// each pass, for the signal the pass sends, and again ahead of each start of a chain's next call
    /// and where every chain is over, so a stop that is recorded by one of those reads starts no
    /// further call and is not read as a run that ended; a call that started between a stop's arrival
    /// and the next read gets the signal at the next pass. Where it returns a fault, the chains that
    /// still hold a call hold one that runs or one that a look has read a stop of.
    fn passes(
        running: &mut [Running<'_>],
        waiting: &mut impl FnMut(&[bool]) -> Result<(), End>,
        send: &impl Fn(&Child, i32) -> io::Result<()>,
    ) -> Result<(), End> {
        for chain in running.iter_mut() {
            chain.start()?;
        }
        let mut next = Instant::now() + TICK;
        loop {
            let stopped = INTERRUPT.recorded();
            for chain in running.iter_mut() {
                match chain.look(stopped, send) {
                    Ok(None) => {}
                    Ok(Some(status)) => {
                        if chain.status == 0 {
                            chain.status = status;
                        }
                        if INTERRUPT.recorded().is_none() {
                            chain.start()?;
                        }
                    }
                    Err(error) => {
                        return Err(End::Fault(format!(
                            "cannot wait for {}: {error}",
                            chain.program
                        )));
                    }
                }
            }
            if running.iter().all(|chain| chain.call.is_none()) {
                return INTERRUPT
                    .recorded()
                    .map_or(Ok(()), |signal| Err(End::Stop(signal)));
            }
            if Instant::now() < next {
                thread::sleep(PAUSE);
                continue;
            }
            next = Instant::now() + TICK;
            let over: Vec<bool> = running.iter().map(|chain| chain.call.is_none()).collect();
            match waiting(&over) {
                // The stop that ended the write is sent to the calls that run at the loop's head.
                Ok(()) | Err(End::Stop(_)) => {}
                Err(fault) => return Err(fault),
            }
        }
    }

    /// Calls `work` with the caller's stream `sink`, [`OUT`] or [`ERR`], as the tool writes it. Where
    /// the stream is a pipe, that is a second open of the pipe that does not block: a write to a pipe
    /// that is full fails at once, whoever filled it, and the caller's descriptor keeps its mode. The
    /// tool makes that open once for each stream and keeps it for its life. Where none is made, as for
    /// a stream that is no pipe, a pipe with no reader and a host that refuses the open, it is the
    /// caller's own descriptor, and a write to one that another writer fills behind the tool's `poll`
    /// can wait until the stream's reader drains it.
    fn on<T>(sink: libc::c_int, work: impl FnOnce(BorrowedFd<'_>) -> T) -> T {
        static PIPES: [OnceLock<Option<File>>; 2] = [const { OnceLock::new() }; 2];
        let [out, err] = &PIPES;
        let (stdout, stderr) = (io::stdout(), io::stderr());
        let (stream, pipe) = if sink == OUT {
            (stdout.as_fd(), out)
        } else {
            (stderr.as_fd(), err)
        };
        let pipe = pipe.get_or_init(|| open_pipe(stream).ok().flatten());
        work(pipe.as_ref().map_or(stream, AsFd::as_fd))
    }

    /// Whether `stream` takes data at once.
    fn takes(stream: BorrowedFd<'_>) -> bool {
        let mut polled = libc::pollfd {
            fd: stream.as_raw_fd(),
            events: libc::POLLOUT,
            revents: 0,
        };
        // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
        let ready = unsafe { libc::poll(&mut polled, 1, 0) };
        ready > 0
    }

    /// Writes `data` to the caller's stream `sink`, through the descriptor of [`on`], and returns
    /// [`End::Stop`] where a stop signal has arrived before the sink took all of it. A piece is at most
    /// `PIPE_BUF` bytes and is written once [`writable`] returns. A pipe takes such a piece whole or none
    /// of it, and where it takes none the tool waits in [`writable`] again, so a stop that arrives
    /// behind the look for one is seen ahead of the next write. A stream that reports an error or a
    /// hang-up, a failed poll and a stream opened for reading alone do not wait, and the write that
    /// follows reports the failure.
    fn put(sink: libc::c_int, data: &[u8]) -> Result<(), End> {
        on(sink, |stream| {
            let mut left = data;
            while !left.is_empty() {
                if let Some(signal) = INTERRUPT.recorded() {
                    return Err(End::Stop(signal));
                }
                writable(stream, || INTERRUPT.check())
                    .map_err(|Interrupted(signal)| End::Stop(signal))?;
                let piece = &left[..left.len().min(libc::PIPE_BUF)];
                // SAFETY: `piece` is a live slice, and the call reads at most `piece.len()` bytes from
                // its start.
                let wrote =
                    unsafe { libc::write(stream.as_raw_fd(), piece.as_ptr().cast(), piece.len()) };
                match usize::try_from(wrote) {
                    Ok(wrote) => left = &left[wrote..],
                    Err(_) => {
                        let error = io::Error::last_os_error();
                        if !matches!(
                            error.kind(),
                            io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                        ) {
                            return Err(End::Fault(format!(
                                "cannot write to descriptor {sink}: {error}"
                            )));
                        }
                    }
                }
            }
            Ok(())
        })
    }

    /// Hands `each` what `source` holds from its position up to the file's end as it stands when the
    /// call starts, at most [`PIECE`] bytes at a time and no empty piece. A byte that is written behind
    /// that end while the call runs is left for a later call, so a writer that keeps appending cannot
    /// hold one call.
    ///
    /// A file that ends ahead of that end, or ahead of the position, is a fault: a command only
    /// appends to a work file, so such a file has lost bytes that the tool was to print or the judge
    /// to read. The call finds two things: a file whose end stands ahead of the call's position when
    /// the call starts, and a read that finds the file's end while bytes up to the end the call
    /// found are still owed. It does not find a cut that
    /// leaves the file's end at or behind both, a cut behind the call's last read, which a later
    /// call on the same descriptor finds by its position, a cut that later appends cover, or a cut
    /// ahead of the first call that reads the file.
    pub(super) fn pieces(
        source: &mut File,
        mut each: impl FnMut(&[u8]) -> Result<(), End>,
    ) -> Result<(), End> {
        let unread = |error: io::Error| End::Fault(format!("cannot read the work file: {error}"));
        let cut = || {
            End::Fault("cannot read the work file: it holds fewer bytes than it held".to_owned())
        };
        let end = source.metadata().map_err(unread)?.len();
        let at = source.stream_position().map_err(unread)?;
        let mut left = end.checked_sub(at).ok_or_else(cut)?;
        let mut piece = vec![0; PIECE];
        while left > 0 {
            let most = usize::try_from(left).map_or(PIECE, |left| left.min(PIECE));
            let read = match source.read(&mut piece[..most]) {
                Ok(0) => return Err(cut()),
                Ok(read) => read,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(unread(error)),
            };
            left = left.saturating_sub(u64::try_from(read).unwrap_or(u64::MAX));
            each(&piece[..read])?;
        }
        Ok(())
    }

    /// The lines of the streams' standard-error files that the judge reads as a cancel or timeout
    /// marker, in the order the tool printed them.
    ///
    /// Under one command such a line stands in the run's text, and the judge refuses the run for it.
    /// The tool holds a test program's standard error apart from the judged text, so it carries each
    /// such line into that text itself, behind the streams' texts. A line is cut and judged by the
    /// judge's own rule. A text between two line ends goes through the selector's reader of an input,
    /// [`read_bytes`](crate::selector::read_bytes), as the run's text does ahead of the judge's parser:
    /// a carriage return reads as a line end and each control sequence of the form that reader
    /// takes out, the form of Cargo's colors, is taken out. That
    /// text, with the space around it taken off, is a marker where the selector's reader of a run
    /// refuses that line alone as a cancel or timeout marker. The tool cuts ahead of that reader,
    /// at each line break the judge's reader knows: those of one byte, a line feed and a carriage
    /// return among them, and U+0085, U+2028 and U+2029 in their whole UTF-8 forms, as the
    /// runner's entry reads the end of its file's last line, by [`runner::ends_line`]. The judge's
    /// input goes through the reader whole, and the tool finds the same lines: a control sequence
    /// holds no line break, so none stands across a cut. The bound on a line so counts the bytes
    /// between two line breaks of that reader. The entry writes no line feed behind a file that
    /// ends at one of them, and what two test programs write on the two sides of it is two
    /// lines for the bound, as it is on the two sides of a line feed.
    ///
    /// A piece of a file can end inside the form of a line break of more bytes than one. The last
    /// one or two bytes taken, where they open a character of more bytes than one and do not end
    /// it, are held apart from the line and count for no bound until the next piece or the file's
    /// end: with the bytes that follow they are a line break, which ends the line ahead of them,
    /// or they are bytes of the line and are held to the bound then. The piece that follows them
    /// is read as one run of bytes with them, in a copy of that piece.
    ///
    /// The judge reads the carried line through that reader a second time, in the judged text. The
    /// reader takes the control sequences out in one pass, which can leave an escape character that
    /// stood ahead of a whole sequence, and in a second pass that character would open a sequence with
    /// the text behind it: of `ESC ESC [ m [ t i m e d` the first pass leaves `ESC [ t i m e d`, and a
    /// second would take `ESC [ t` out. So a marker is written with the replacement character in the place
    /// of each escape character the pass left. The written line holds no escape character, so the
    /// judge's reader leaves it as it stands, and it is the marker it was: a marker's rule names no
    /// escape character, and the character it reads in the place of one is any character.
    ///
    /// Each marker goes to the work file `spool` as it is found, as the bytes the judged text takes for
    /// it: a line feed, the line and a line feed. The line feed ahead of a marker ends a last line that a
    /// chain's text left open.
    ///
    /// A byte sequence that is no UTF-8 text is
    /// read as the replacement character. The tool holds one line of a standard-error file at a time
    /// for this, and a line holds no more bytes than the selector's
    /// reader takes of an input. Two copies of the line stand at once at most: the line with the decoded
    /// text of one that is no UTF-8 text, or the decoded text with the one that the reader took the
    /// control sequences out of. A marker is looked for and written where it stands in the last of
    /// them. A line of more
    /// bytes is a fault ahead of the piece that would pass the bound, so what the tool holds does not
    /// grow with a file that holds no line end. A line that passes the bound once it is decoded
    /// is a fault as well, ahead of the decoded copy. Neither is ever read as a line with
    /// no marker, since the
    /// judge refuses a run's text of that size from one command.
    pub(super) struct Markers {
        /// The bytes behind the last line end of the pieces taken so far, less those held apart.
        open: Vec<u8>,
        /// The last bytes taken, where they open a character of more bytes than one and do not
        /// end it: two at most, which stand in no line yet.
        apart: Vec<u8>,
        /// The work file that takes the markers found, behind a buffer of a few thousand bytes.
        spool: BufWriter<File>,
        /// The most bytes of one line that `open` holds.
        bound: u64,
    }

    impl Markers {
        /// No marker yet, with `bound` as the most bytes of a line and `spool` as the file that takes
        /// the markers. A run's bound is the selector's on an input,
        /// [`READ_BYTES`](crate::selector::READ_BYTES).
        pub(super) fn within(bound: u64, spool: File) -> Self {
            Self {
                open: Vec::new(),
                apart: Vec::new(),
                spool: BufWriter::new(spool),
                bound,
            }
        }

        /// Writes the marker `line` to the spool.
        fn found(&mut self, line: &str) -> Result<(), End> {
            let spool = &mut self.spool;
            let mut write = || {
                spool.write_all(b"\n")?;
                let mut pieces = line.split('\u{1b}');
                spool.write_all(pieces.next().unwrap_or_default().as_bytes())?;
                for piece in pieces {
                    spool.write_all("\u{fffd}".as_bytes())?;
                    spool.write_all(piece.as_bytes())?;
                }
                spool.write_all(b"\n")
            };
            write().map_err(unspooled)
        }

        /// Hands the spool's file what its buffer still holds.
        pub(super) fn spooled(&mut self) -> Result<(), End> {
            self.spool.flush().map_err(unspooled)
        }

        /// Takes the next piece of a standard-error file, and returns the fault of a line in it that
        /// passes the bound or that the selector's reader refuses. A line ends at each line break
        /// that [`line_break`] finds: a byte below 0x80 that the crate's
        /// [`is_line_break`](crate::text::is_line_break) names, and the whole UTF-8 form of
        /// U+0085, U+2028 or U+2029. The last byte of such a form with no lead byte ahead of it,
        /// as a lone 0x85, and such a byte inside another character, as the second byte of
        /// U+00C5, end no line. The bytes held apart from the piece before stand ahead of this
        /// piece's first byte, so a line break that the two pieces hold between them ends a line
        /// as one inside a piece does.
        pub(super) fn take(&mut self, piece: &[u8]) -> Result<(), End> {
            if self.apart.is_empty() {
                return self.cut(piece);
            }
            let mut joined = std::mem::take(&mut self.apart);
            joined.extend_from_slice(piece);
            self.cut(&joined)
        }

        /// Cuts `run` into lines: the next bytes of the file, a piece of it or, where bytes of
        /// the piece before stand apart, those bytes and the piece behind them. `run` starts at
        /// no boundary of a character that its caller holds it to: [`opened`] holds apart two
        /// bytes at most, so the last byte of a character of four bytes, whose first three the
        /// piece before ended with, starts the next run, as a continuation byte behind bytes
        /// that are no UTF-8 text can. [`line_break`] reads a continuation byte with no lead
        /// byte ahead of it in `run` as no line break. Each line that a line break of `run` ends is held
        /// and read, without the line break. Of the bytes behind the last line break, those that
        /// [`opened`] counts are held apart, and the others are held as the start of the next
        /// line.
        fn cut(&mut self, run: &[u8]) -> Result<(), End> {
            let mut rest = run;
            while let Some(broken) = line_break(rest) {
                self.hold(&rest[..broken.start])?;
                self.close()?;
                rest = &rest[broken.end..];
            }
            let (line, apart) = rest.split_at(rest.len() - opened(rest));
            self.hold(line)?;
            self.apart.extend_from_slice(apart);
            Ok(())
        }

        /// Adds `fragment` to the bytes behind the last line end, or returns the fault of a line
        /// that would then hold more bytes than the bound, with nothing added.
        fn hold(&mut self, fragment: &[u8]) -> Result<(), End> {
            let held = u64::try_from(self.open.len() + fragment.len()).unwrap_or(u64::MAX);
            if held > self.bound {
                return Err(End::Fault(format!(
                    "cannot look for a marker: a line of a standard-error file holds more than {} \
                     bytes",
                    self.bound
                )));
            }
            self.open.extend_from_slice(fragment);
            Ok(())
        }

        /// Reads the bytes behind the last line end as a line, at a line end and at a file's end, and
        /// holds them no longer. Bytes that stand apart are bytes of that line by then, held to
        /// the bound as every other: at a file's end no byte follows that could make a line break
        /// of them. A line that is UTF-8 text goes to the selector's reader as the
        /// buffer that held it, with no copy. A line that is none is decoded with the replacement
        /// character in the place of each byte sequence that is no UTF-8 text, which can make a line
        /// within the bound longer than the bound: the tool counts the decoded line's bytes ahead of
        /// that copy, and a count above the bound is the fault this returns, with no copy made. The
        /// selector's reader then refuses neither more bytes than its bound,
        /// [`READ_BYTES`](crate::selector::READ_BYTES), nor bytes that are no UTF-8 text; a refusal
        /// of it is a fault all the same.
        pub(super) fn close(&mut self) -> Result<(), End> {
            let apart = std::mem::take(&mut self.apart);
            self.hold(&apart)?;
            let decoded = match String::from_utf8(std::mem::take(&mut self.open)) {
                Ok(text) => text,
                Err(undecoded) => {
                    let line = undecoded.into_bytes();
                    // The lossy decoding writes each maximal sequence that is no UTF-8 text as one
                    // replacement character, three bytes.
                    let longer = line
                        .utf8_chunks()
                        .map(|chunk| {
                            chunk.valid().len() + 3 * usize::from(!chunk.invalid().is_empty())
                        })
                        .sum::<usize>();
                    if u64::try_from(longer).unwrap_or(u64::MAX) > self.bound {
                        return Err(End::Fault(format!(
                            "cannot look for a marker: a line of a standard-error file holds more \
                             than {} bytes once its bytes that are no UTF-8 text read as the \
                             replacement character",
                            self.bound
                        )));
                    }
                    String::from_utf8_lossy(&line).into_owned()
                }
            };
            let source = "a line of a standard-error file";
            let text = crate::selector::read_bytes(source, decoded.into_bytes())
                .map_err(|refusal| End::Fault(format!("cannot look for a marker: {refusal}")))?;
            let read = text
                .to_str()
                .expect("a text decoded from UTF-8 holds no lone surrogate");
            for range in text.line_ranges() {
                let line = strip_str(&read[range]);
                // `Line::read` is the rule by which the judge's parser reads each line of a run. A
                // lone verdict is the one line it reads by the line ahead, and that is no marker.
                if matches!(Line::read(line, false), Line::Marker) {
                    self.found(line)?;
                }
            }
            Ok(())
        }
    }

    /// The fault of a failed write to the work file of the markers.
    fn unspooled(error: io::Error) -> End {
        End::Fault(format!("cannot write the marker lines: {error}"))
    }

    /// Where the first line break of `bytes` stands, from its first byte to behind its last, as
    /// the judge's reader knows a line break: a byte below 0x80 that the crate's
    /// [`is_line_break`](crate::text::is_line_break) names, which is a character of its own in
    /// UTF-8 text and in bytes that are none, or the whole UTF-8 form of a longer one, U+0085,
    /// U+2028 or U+2029, of two or three bytes. The longer ones are read by the rule of the
    /// runner's entry, [`runner::ends_line`], over the bytes of a form. A form of more bytes than
    /// one ends at a continuation byte, `0x80` to `0xbf`, and starts at a lead byte: one of
    /// `0xc0` to `0xdf` just ahead of that byte opens a form of two bytes, and one of `0xe0` to
    /// `0xef` with one continuation byte between the two opens a form of three. A continuation
    /// byte that no such lead byte precedes ends no form, and no line.
    fn line_break(bytes: &[u8]) -> Option<Range<usize>> {
        let ends = |&byte: &u8| {
            if byte.is_ascii() {
                crate::text::is_line_break(u32::from(byte))
            } else {
                byte & 0xc0 == 0x80
            }
        };
        let mut from = 0;
        loop {
            let last = from + bytes[from..].iter().position(ends)?;
            if bytes[last].is_ascii() {
                return Some(last..last + 1);
            }
            let width = match bytes[..last] {
                [.., lead] if lead & 0xe0 == 0xc0 => Some(2),
                [.., lead, middle] if lead & 0xf0 == 0xe0 && middle & 0xc0 == 0x80 => Some(3),
                _ => None,
            };
            if let Some(width) = width {
                let form = last + 1 - width..last + 1;
                if runner::ends_line(&bytes[form.clone()]) {
                    return Some(form);
                }
            }
            from = last + 1;
        }
    }

    /// How many of the last bytes of `bytes`, two at most, open a character of more bytes than
    /// one and do not end it. With the bytes that follow them they can be a line break of more
    /// bytes than one, the longest of which holds three; a longer start of a character cannot.
    fn opened(bytes: &[u8]) -> usize {
        let opens = |&count: &usize| {
            std::str::from_utf8(&bytes[bytes.len() - count..])
                .is_err_and(|error| error.valid_up_to() == 0 && error.error_len().is_none())
        };
        (1..=bytes.len().min(2)).find(opens).unwrap_or(0)
    }

    /// Writes to standard output what the test programs of the stream `name` wrote to standard error,
    /// the file `errors` from its position onward: one line of the tool's that says whose text follows
    /// and that it stands apart from the judged text, the file's bytes, and a line end where the last
    /// of them is none. It writes nothing for a file that holds no byte. It gives `markers` the bytes
    /// it writes, and ends the file's last line there; a line that `markers` cannot read is the fault
    /// it returns.
    pub(super) fn section(name: &str, errors: &mut File, markers: &mut Markers) -> Result<(), End> {
        let mut last = None;
        pieces(errors, |piece| {
            if last.is_none() {
                let line = format!(
                    "{NAME}: what the test programs of the stream {name} wrote to standard error, apart \
                     from the judged text:\n"
                );
                put(OUT, line.as_bytes())?;
            }
            last = piece.last().copied();
            put(OUT, piece)?;
            markers.take(piece)
        })?;
        markers.close()?;
        match last {
            Some(byte) if byte != b'\n' => put(OUT, b"\n"),
            _ => Ok(()),
        }
    }

    /// What one chain leaves for standard output: the chain's file, opened for reading, and for a
    /// stream its name with its standard-error file, opened for reading.
    struct Text {
        written: File,
        apart: Option<(&'static str, File)>,
    }

    /// What the tool writes for the judge while the streams run: the judge's text, the markers of the
    /// standard-error sections on their way to a work file, and that work file, opened for reading.
    struct Judged<'t> {
        text: &'t mut File,
        markers: Markers,
        spool: File,
    }

    /// `shown` runs the chains of `chains` side by side, as [`ended`] does, and writes each chain's
    /// text to standard output in the chains' order: the chain's file whole, and behind it the
    /// [`section`] of its standard-error file where it has one, with no chain's text inside another's.
    /// The first chain's file is copied every [`TICK`] while its chain runs. A later chain's file
    /// follows from its start once every chain ahead of it is over, and is copied every [`TICK`] from
    /// then on. A chain's text ends where its file ended when the tool's last copy of it began: the
    /// first copy of a pass that began once the tool had read the end of the chain's last call. A
    /// byte that a process the chain left behind writes later is not copied.
    ///
    /// Where a chain that is not the last is over, and its text holds a byte and ends at no line feed,
    /// `shown` writes one line feed behind that text, to standard output and to `judged` alike and
    /// ahead of the chain's standard-error section, so the next chain's first line starts at a line's
    /// start. A text that holds no byte, a text that ends at a line feed, the last chain's text and a
    /// copy of a chain that still runs get none. The joins between the calls of one chain stay as
    /// the calls wrote them. Beside the statuses `shown` returns one line for each call that ended inside
    /// a line of its chain's file, as [`torn`] gives them.
    ///
    /// Each piece of a chain's file that goes to standard output is appended to the text of `judged`,
    /// where one is given, behind the write that printed it. No other byte of a standard-error file is,
    /// but each of its lines that the judge reads as a cancel or timeout marker, as [`Markers`] finds
    /// them: behind the last chain's text, that text takes each such line of the printed sections as a
    /// line of its own, in the sections' order, copied in pieces from the work file that holds them. Its
    /// bytes are then the chains' texts as standard output
    /// holds them, in the chains' order, each with the line feed that `shown` wrote behind it, and
    /// behind them those lines. A chain with a standard-error file comes with a `judged`.
    fn shown(
        chains: Vec<(Chain, Text)>,
        mut judged: Option<Judged<'_>>,
    ) -> Result<(Vec<i32>, Vec<String>), End> {
        let unjudged =
            |error: io::Error| End::Fault(format!("cannot write the judge's text: {error}"));
        let (mut chains, mut texts): (Vec<_>, Vec<_>) = chains.into_iter().unzip();
        let mut at = 0;
        let count = texts.len();
        // The last byte of the pieces of the chain at `at`, across every copy of that chain's file, a
        // copy that finds no byte among them, and none while the chain's text holds no byte. No write
        // follows a write that failed, so a line feed stands only behind a text that was written whole.
        let mut last = None;
        // Writes `bytes` to standard output and, behind that write, to the judge's text where one is given.
        let both = |judged: &mut Option<Judged<'_>>, bytes: &[u8]| {
            put(OUT, bytes)?;
            judged.as_mut().map_or(Ok(()), |judged| {
                judged.text.write_all(bytes).map_err(unjudged)
            })
        };
        let mut pass = |over: &[bool]| {
            while let Some(text) = texts.get_mut(at) {
                // A chain that was over ahead of this copy wrote no byte behind it, so the copy reaches
                // the end of the chain's text and the next chain's text may follow.
                let whole = over[at];
                pieces(&mut text.written, |piece| {
                    last = piece.last().copied();
                    both(&mut judged, piece)
                })?;
                if !whole {
                    break;
                }
                // A completed boundary between two chains' texts: this chain is over, its text is
                // whole, and another chain's text follows. Where the text holds a byte and its last
                // byte is no line feed, one line feed ends its open last line, on standard output and
                // in `judged` alike and ahead of the chain's standard-error section, so the next
                // chain's first line starts at a line's start for the reader and for the judge.
                let open = last.take().is_some_and(|byte| byte != b'\n');
                if open && at + 1 < count {
                    both(&mut judged, b"\n")?;
                }
                if let (Some((name, errors)), Some(judged)) = (&mut text.apart, &mut judged) {
                    section(name, errors, &mut judged.markers)?;
                }
                at += 1;
            }
            Ok(())
        };
        let statuses = ended(&mut chains, &mut pass)?;
        pass(&vec![true; statuses.len()])?;
        if let Some(Judged {
            text,
            mut markers,
            mut spool,
        }) = judged
        {
            markers.spooled()?;
            pieces(&mut spool, |piece| text.write_all(piece).map_err(unjudged))?;
        }
        Ok((statuses, torn(&chains)))
    }

    /// Makes the work file `path` and returns it opened for writing. The name holds no entry before:
    /// an entry that stands there, a link among them, is a fault, and is neither followed, opened nor
    /// cut.
    fn made(path: &Path) -> Result<File, End> {
        File::options()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| End::Fault(format!("cannot make {}: {error}", path.display())))
    }

    /// Opens for reading the work file `path` that `made` holds open, through that descriptor's entry
    /// in the calling thread's own descriptor table and not by the file's name: a second open of the
    /// same file, with a position of its own, whatever stands at the name by then. The crate's
    /// `verify_receipts::reopened` makes the open and holds the opened file to the device and inode of
    /// `made`.
    pub(super) fn read_of(made: &File, path: &Path) -> Result<File, End> {
        made.metadata()
            .and_then(|entry| {
                crate::verify_receipts::reopened(made, &entry).map_err(io::Error::from)
            })
            .map_err(|error| End::Fault(format!("cannot read {}: {error}", path.display())))
    }

    /// A duplicate of the work file `file`'s descriptor.
    fn copied(file: &File) -> Result<File, End> {
        file.try_clone()
            .map_err(|error| End::Fault(format!("cannot share a work file: {error}")))
    }

    /// `command` with `sink` as both of its streams.
    fn into(command: &mut Command, sink: &File) -> Result<(), End> {
        command.stdout(copied(sink)?).stderr(copied(sink)?);
        Ok(())
    }

    /// Makes the file `path`, gives each call of `calls` that file as both of its streams, and returns
    /// the calls with what [`ended`] takes to find a line that one of them left open, and the file
    /// opened for reading. The calls share one open file, so each writes behind
    /// what the call ahead of it wrote. `name` is what the calls write, as a line names it.
    fn chain(name: String, path: &Path, mut calls: Vec<Command>) -> Result<(Chain, File), End> {
        let sink = made(path)?;
        for call in &mut calls {
            into(call, &sink)?;
        }
        let written = read_of(&sink, path)?;
        let shared = Shared {
            name,
            written: copied(&written)?,
            path: path.to_owned(),
            open: Vec::new(),
        };
        Ok(((calls, Some(shared)), written))
    }

    /// The most bytes of `uname -m`'s output that the tool takes: an architecture's name is a few. The
    /// tool reads one byte more than these, which shows output that is longer.
    const ARCH_BYTES: u64 = 256;

    /// What `uname -m` prints, without the space around it. The tool starts `uname` with the null
    /// device as its standard input and a file of the directory `work` as its standard output, and waits
    /// for it as [`ended`] waits for a call: a stop signal is sent to it once, and the tool then ends
    /// with the stop. Output of more than [`ARCH_BYTES`] bytes and output that is no UTF-8 are faults:
    /// the judge is asked for the architecture `uname` printed and for no other. The tool looks at
    /// the file's length every [`TICK`] while `uname` runs, and a length above the bound is the
    /// fault then: `uname` gets SIGTERM and is waited for, as a call is behind any fault, so a
    /// `uname` that prints on and ends on SIGTERM is not waited for to its own end; one that does
    /// not end on SIGTERM is, and can write on meanwhile. The look bounds no write: the file can
    /// hold what `uname` wrote between two looks and up to its end.
    fn architecture(work: &Path) -> Result<String, End> {
        let path = work.join("arch.txt");
        let sink = made(&path)?;
        let printed = read_of(&sink, &path)?;
        let unread =
            |error: io::Error| End::Fault(format!("cannot read {}: {error}", path.display()));
        let long = || End::Fault(format!("uname printed more than {ARCH_BYTES} bytes"));
        let mut call = Command::new("uname");
        call.arg("-m").stdin(Stdio::null()).stdout(sink);
        ended(&mut [(vec![call], None)], |_| {
            if printed.metadata().map_err(unread)?.len() > ARCH_BYTES {
                return Err(long());
            }
            Ok(())
        })?;
        let mut bytes = Vec::new();
        (&printed)
            .take(ARCH_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(unread)?;
        if u64::try_from(bytes.len()).is_ok_and(|read| read > ARCH_BYTES) {
            return Err(long());
        }
        let text = String::from_utf8(bytes)
            .map_err(|error| End::Fault(format!("uname printed no UTF-8 text: {error}")))?;
        Ok(text.trim().to_owned())
    }

    /// The first status of `statuses` that is above 0, or 0 where none is.
    fn first(statuses: &[i32]) -> i32 {
        statuses
            .iter()
            .copied()
            .find(|&status| status != 0)
            .unwrap_or(0)
    }

    /// Runs the build step and, where it ends 0, the streams, with their files under the directory `work`,
    /// and returns the suite's status: the build step's where that is above 0, else the first above 0
    /// among the streams in the table's order, with the lines of [`torn`] over the streams. `runner`
    /// gives the runner word of a stream from the
    /// stream's standard-error file. It appends to `judged` the streams' files in the table's order as
    /// it prints them and, behind them, each cancel or timeout marker of the standard-error sections
    /// it prints, the text the judge reads, and nothing where no stream ran.
    fn suite(
        work: &str,
        words: &Words<'_>,
        runner: impl Fn(&str) -> String,
        judged: &mut File,
    ) -> Result<(i32, Vec<String>), End> {
        let under = |name: &str| Path::new(work).join(name);
        // The judge does not read the build step's text, so nothing looks at the join of its two calls.
        let ((build, _), written) =
            chain("build step".to_owned(), &under("build.txt"), words.build())?;
        let apart = None;
        let built = shown(vec![((build, None), Text { written, apart })], None)?.0[0];
        if built != 0 {
            return Ok((built, Vec::new()));
        }
        let mut streams = Vec::new();
        for (name, calls) in STREAMS {
            // The stream's standard-error file stands before a call of the stream starts: the runner's
            // entry makes none, and the tool prints the file whatever runner the calls ran under.
            let errors = format!("{work}/{name}.err");
            let apart = {
                let path = Path::new(&errors);
                Some((name, read_of(&made(path)?, path)?))
            };
            let text = under(&format!("{name}.txt"));
            let calls = words.stream(calls, &runner(&errors));
            let (calls, written) = chain(format!("stream {name}"), &text, calls)?;
            streams.push((calls, Text { written, apart }));
        }
        let path = under("markers.txt");
        let sink = made(&path)?;
        let judged = Judged {
            text: judged,
            spool: read_of(&sink, &path)?,
            markers: Markers::within(READ_BYTES, sink),
        };
        let (statuses, open) = shown(streams, Some(judged))?;
        Ok((first(&statuses), open))
    }

    /// The status that stands in the judge's place where the run is not judged: the one with which the
    /// judge refuses a run.
    const UNJUDGED: i32 = 4;

    /// Runs the suite, the listings and the judge with their files under `work`, and returns the tool's status.
    /// Where a call of a stream or of a listing ended inside a line of its file, no judge runs.
    fn judged(top: &Path, work: &Path, arguments: &[OsString]) -> Result<i32, End> {
        let binary = std::env::current_exe()
            .map_err(|error| End::Fault(format!("cannot name the tools binary: {error}")))?;
        // The runner word holds these three paths as TOML strings, so each is UTF-8 text.
        let worded = |what: &str, path: &Path| {
            path.to_str().map(str::to_owned).ok_or_else(|| {
                End::Fault(format!(
                    "the {what} {} has a path that is no UTF-8 text, which the runner word cannot hold",
                    path.display()
                ))
            })
        };
        let tools = worded("tools binary", &binary)?;
        let checkout = worded("top level", top)?;
        let named = worded("work directory", work)?;
        let words = Words::of(arguments);
        let [output, listing, ignored] =
            ["run.txt", "list.txt", "ignored.txt"].map(|name| work.join(name));
        let mut statuses = Vec::with_capacity(4);
        let mut open;
        {
            // The judge's text is made ahead of the first command, and the tool writes it through this
            // one open file.
            let mut text = made(&output)?;
            let status;
            (status, open) = suite(
                &named,
                &words,
                |errors| calls::runner(&tools, &checkout, errors),
                &mut text,
            )?;
            statuses.push(status);
        }
        for (name, path, last) in [
            ("listing", &listing, None),
            ("ignored listing", &ignored, Some("--ignored")),
        ] {
            let (calls, mut written) = chain(name.to_owned(), path, words.listing(last))?;
            let mut chains = [calls];
            let status = ended(&mut chains, |_| Ok(()))?[0];
            open.extend(torn(&chains));
            statuses.push(status);
            if status != 0 {
                pieces(&mut written, |piece| put(ERR, piece))?;
            }
        }
        let judge = if open.is_empty() {
            let arch = architecture(work)?;
            let words: Vec<OsString> = [
                "run".into(),
                "--cfg".into(),
                "ordinary".into(),
                "--arch".into(),
                arch.into(),
                "--list".into(),
                listing.clone().into_os_string(),
                "--ignored".into(),
                ignored.clone().into_os_string(),
                "--output".into(),
                output.clone().into_os_string(),
                "--exit".into(),
                statuses[0].to_string().into(),
            ]
            .into();
            let (mut judged, mut said) = (Vec::new(), Vec::new());
            statuses.push(i32::from(crate::selector::serve(
                top,
                &words,
                &mut judged,
                &mut said,
            )));
            put(OUT, &judged)?;
            put(ERR, &said)?;
            statuses[3].to_string()
        } else {
            for line in &open {
                put(ERR, line.as_bytes())?;
            }
            statuses.push(UNJUDGED);
            "gave no verdict".to_owned()
        };
        let code = first(&statuses);
        put(
            ERR,
            format!(
                "{NAME}: exit {code}: the suite ended {}, the listing {}, the ignored listing {}, the \
                 selection judge {judge}\n",
                statuses[0], statuses[1], statuses[2]
            )
            .as_bytes(),
        )?;
        Ok(code)
    }

    /// Why a directory with the owner `owner` and the mode `mode` holds no work directory of a tool whose
    /// effective user is `user`, or `None` where it may. The tool reaches its work directory by its name in
    /// that parent, and whoever can rename an entry of the parent can put another directory under the name:
    /// the parent's owner, and each account that can write the parent unless the parent is sticky. So the
    /// owner is `user` or root, and a parent that its group or other users can write is sticky.
    pub fn refused(owner: u32, mode: u32, user: u32) -> Option<&'static str> {
        if owner != user && owner != 0 {
            Some("is owned by another user, who can rename the tool's directory there")
        } else if mode & SHARED != 0 && mode & STICKY == 0 {
            Some(
                "can be written by its group or by other users and is not sticky, so another user can \
                 rename the tool's directory there",
            )
        } else {
            None
        }
    }

    /// The refusal of the work directory's parent `parent`, whose status is `found`, or `None` where the
    /// tool may make its directory there: the parent is a directory that [`refused`] passes for `user`,
    /// the tool's effective user. It looks nothing up, so it judges the directory that the caller's
    /// lookup found.
    pub(super) fn parent_refusal(parent: &Path, found: &Metadata, user: u32) -> Option<String> {
        let shown = parent.display();
        if !found.is_dir() {
            return Some(format!(
                "the work directory's parent {shown} is no directory"
            ));
        }
        refused(found.uid(), found.mode(), user).map(|why| {
            format!("the work directory's parent {shown} {why}; name another directory in TMPDIR")
        })
    }

    /// Writes `line` to standard error, through the descriptor of [`on`], in pieces of at most `PIPE_BUF`
    /// bytes, each where the stream takes
    /// data at once. A pipe takes such a piece whole or none of it, and no write to it waits. `say`
    /// looks for no stop signal. Where it writes the line of a refusal, of a stop, of a fault or of a
    /// failed removal, the tool has its end: a stop signal that arrives
    /// during such a write is read by no step behind it and leaves the tool's status as it is when the
    /// write returns. Where it writes the line of a signal that the kernel refused, calls still run,
    /// and the next pass or the fault's wait reads the stop record again. The record keeps the
    /// first stop signal alone, so a stop signal that arrives during the write is read there only
    /// where it is the first that the tool records, as it can be during the line of a refused
    /// SIGTERM of the fault; one that arrives during the line of a refused stop signal is read by
    /// no step. Where the stream takes no data, or a write moves no byte or fails for another
    /// cause than an interruption, the rest of the line is dropped; a write that `EINTR`
    /// interrupts is tried again, behind a new look whether the stream takes data.
    fn say(line: &str) {
        on(ERR, |stream| {
            let mut left = line.as_bytes();
            while !left.is_empty() && takes(stream) {
                let piece = &left[..left.len().min(libc::PIPE_BUF)];
                // SAFETY: `piece` is a live slice, and the call reads at most `piece.len()` bytes from
                // its start.
                let wrote =
                    unsafe { libc::write(stream.as_raw_fd(), piece.as_ptr().cast(), piece.len()) };
                match usize::try_from(wrote) {
                    Ok(0) => return,
                    Ok(wrote) => left = &left[wrote..],
                    Err(_) if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => return,
                }
            }
        });
    }

    /// The directory the work directory is made in for a tool whose effective user is `user`, as an
    /// absolute path with its links resolved: `TMPDIR` where it is set and not empty, else `/tmp`. A
    /// relative `TMPDIR` is taken from the tool's
    /// working directory: the runner word names a file under it to a test program, which Cargo starts
    /// in its package's directory. The links are resolved in this process, so a component that names
    /// another directory in another process, as `/proc/self` does, names this process's in the word.
    ///
    /// The error is the tool's line without its name. A path that does not resolve is refused: the
    /// spelling goes into no runner word. The links are resolved by their text, and a link of a
    /// process file system, as `/proc/PID/root` is, can read as a path that names another directory
    /// than a lookup of the spelling reaches. So the resolved path is taken only where a lookup of
    /// it and a lookup of the spelling find one device and inode. That holds the two lookups to
    /// one directory when they are made; it holds no mount, and no later lookup. The status that the
    /// lookup of the resolved path read is the one that [`parent_refusal`] judges.
    fn parent(tmpdir: Option<&OsStr>, user: u32) -> Result<PathBuf, String> {
        let (real, found) = parent_by(tmpdir, |named| fs::canonicalize(named))?;
        match parent_refusal(&real, &found, user) {
            Some(refusal) => Err(refusal),
            None => Ok(real),
        }
    }

    /// The path of [`parent`] ahead of its judgment, with the status that the lookup of that path read,
    /// and with `resolved` as the resolution of the links of a path.
    pub(super) fn parent_by(
        tmpdir: Option<&OsStr>,
        resolved: impl FnOnce(&Path) -> io::Result<PathBuf>,
    ) -> Result<(PathBuf, Metadata), String> {
        let named = std::path::absolute(
            tmpdir
                .filter(|path| !path.is_empty())
                .unwrap_or(OsStr::new("/tmp")),
        )
        .map_err(|error| {
            format!("cannot name the work directory's parent from the working directory: {error}")
        })?;
        let shown = named.display();
        let real = resolved(&named).map_err(|error| {
            format!("the work directory's parent {shown} cannot be resolved: {error}")
        })?;
        let found = |path: &Path| {
            fs::metadata(path).map_err(|error| {
                let shown = path.display();
                format!("the work directory's parent {shown} cannot be read: {error}")
            })
        };
        let (spelled, found) = (found(&named)?, found(&real)?);
        if (spelled.dev(), spelled.ino()) != (found.dev(), found.ino()) {
            return Err(format!(
                "the work directory's parent {shown} names another directory than {}, the path \
                 its links resolve to by their text",
                real.display()
            ));
        }
        Ok((real, found))
    }

    /// The tool's exit code for the status `code`: a status is 0 to 255, and any other reads 1.
    fn exit(code: i32) -> u8 {
        u8::try_from(code).unwrap_or(1)
    }

    /// Runs the tool over the checkout at `top` with the arguments `arguments` and returns its exit code:
    /// `tmpdir` is the value of `TMPDIR`, and `overflow` the file of the kernel's overflow user id.
    pub fn run_tool(
        top: &Path,
        arguments: &[OsString],
        tmpdir: Option<&OsStr>,
        overflow: &Path,
    ) -> u8 {
        // Under the signal's default action a write of a line past the file size limit would end the
        // tool by the signal, with no status, so a failed catch is a status with no line.
        if catch_file_size_signal().is_err() {
            return 1;
        }
        if let Err(error) = install_handlers() {
            say(&format!(
                "{NAME}: cannot handle the stop signals: {error}\n"
            ));
            return 1;
        }
        if let Err(reason) = refuse_ignored_sigchld() {
            say(&format!("{NAME}: {reason}\n"));
            return 1;
        }
        // SAFETY: `geteuid` takes no argument, touches no memory of the caller and always succeeds.
        let user = unsafe { libc::geteuid() };
        if let Some(refusal) = runner::caller_refusal(user, overflow) {
            say(&format!("{NAME}: {refusal}\n"));
            return 1;
        }
        let parent = match parent(tmpdir, user) {
            Ok(parent) => parent,
            Err(refusal) => {
                say(&format!("{NAME}: {refusal}\n"));
                return 1;
            }
        };
        let work = match make_temp_dir(PREFIX, &parent) {
            Ok(work) => work,
            Err(error) => {
                say(&format!("{NAME}: {error}\n"));
                return 1;
            }
        };
        let ended = judged(top, &work, arguments);
        let removed = fs::remove_dir_all(&work);
        let code = match ended {
            Ok(code) => exit(code),
            Err(End::Stop(signal)) => {
                say(&format!("{NAME}: stopped by signal {signal}\n"));
                exit(128 + signal)
            }
            Err(End::Fault(fault)) => {
                say(&format!("{NAME}: {fault}\n"));
                1
            }
        };
        match removed {
            Ok(()) => code,
            Err(error) => {
                say(&format!(
                    "{NAME}: cannot remove the work directory {}: {error}\n",
                    work.display()
                ));
                1
            }
        }
    }

    /// Runs the tool over the checkout at `top` with the arguments `args` and returns its exit code.
    ///
    /// `run` is meant to run once, in a process of its own that ends with the code it returns.
    ///
    /// Where the first word of `args` is the runner's entry word, `run` is the entry, as the module
    /// `runner` states it: it reads no `top`, installs none of the three stop signals' handlers of a
    /// run of the suite,
    /// replaces the calling process with
    /// the program the words name, and returns only where that program did not start. It can then
    /// return with the process's standard error turned to the entry's file, with a handler of
    /// SIGXFSZ installed and with SIGPIPE ignored, the two settings behind which alone it writes its
    /// one line. Every other
    /// `args` is a run of the suite, and the rest of this comment is about that run.
    ///
    /// It installs handlers of SIGXFSZ, SIGTERM,
    /// SIGINT and SIGHUP that stay behind its return, unblocks the three stop signals in the calling
    /// thread, and keeps a stop signal that the process ignored at its start ignored. It sets no
    /// disposition of SIGPIPE: the calling process is to ignore that signal, as the startup of a Rust
    /// binary does, so that a write to a pipe with no reader fails and is the fault the module
    /// states. Under that signal's default action, and with the signal unblocked in the thread that
    /// writes, such a write ends the process, with no command
    /// signalled or waited for and the work directory left; where that thread blocks the signal, the
    /// write fails and the signal stays pending. The calling
    /// process has no other waiter while `run` runs: no other code of it waits for any child, so each
    /// command `run` starts stays unreaped, and its id its own, until `run`'s wait reads its end.
    pub fn run(top: &Path, args: &[OsString]) -> u8 {
        if let [entry, words @ ..] = args
            && entry == runner::ENTRY
        {
            return runner::run(words);
        }
        run_tool(
            top,
            args,
            std::env::var_os("TMPDIR").as_deref(),
            Path::new(runner::OVERFLOW),
        )
    }
}

/// On a target other than Linux, `run` writes the Linux requirement to standard error and returns 2.
/// It sets no disposition of SIGPIPE: under that signal's default action, and with the signal
/// unblocked in the thread that writes, a write of the line to a
/// pipe with no reader ends the process; where that thread blocks the signal, the write fails, the
/// line is dropped and `run` returns 2.
#[cfg(not(target_os = "linux"))]
pub fn run(_top: &std::path::Path, _args: &[std::ffi::OsString]) -> u8 {
    use std::io::Write;
    let _ = std::io::stderr().write_all(b"suite-with-selection: error: the tool needs Linux\n");
    2
}
