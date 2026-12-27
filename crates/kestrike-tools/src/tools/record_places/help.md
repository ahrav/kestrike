Check that each quotation of the durability and assumptions records stands in the file it cites.

Usage:
  record-places pinned
  record-places moved

The records are `docs/durability-guarantees.md` and `docs/storage-assumptions.md` under the
checkout's top level, which `scripts/tool.sh` sets to its own checkout. Both readings take the
records from the working tree.

The form of a record. On a line, a code span runs from a backtick to the next backtick, and a
quotation runs from a straight quotation mark to the next one, or from an opening double
curved mark to the next closing double curved mark. A single curved mark, the form of an
apostrophe, opens and closes nothing. The span that opens first holds every mark inside it as
text, so a quotation keeps its backticks and a quotation in double curved marks keeps its
straight marks. A
code span names a path where it holds two or more parts joined by `/`, each of ASCII letters,
digits, `.`, `_` and `-` and none of them `.` or `..`. A quotation is a place of the path named
last before it in its section; a line that starts with `#` starts a section. A quotation behind
the record's own path is a fault: its own line holds its words, so a search of the record finds
them whatever the record says elsewhere. The own path is told in letters of either case and
with the trailing dots of each part taken off, since a file system that folds case and drops
a name's trailing dots opens the record under those spellings. The quotation
`not stated` is the record's own word for a cell and is counted apart. The record names the
commit its places were read at once, as a code span of a full commit id, whose letters may be
of either case, behind the words `read at commit`, with any white space between them, a line
break included. The three words match in either letter case, with the asterisks of emphasis
taken off around a word, around the mark behind the last word and ahead of the span, and
with at most one colon, comma or opening parenthesis between the last word and the span. The word
`read` stands alone or directly behind an ASCII character other than a letter, a digit and an
underscore, as in `(read`. So `sys_read` opens no declaration, and no more does `read`
directly behind a character outside ASCII other than white space, a combining mark among
them. White space of any script, a no-break space included, sets `read` alone, and so does
the end of a code span or a quotation and a stray closing mark ahead of it. Each code
span behind those words is a declaration: a second one, and a sole one that is no full commit
id, leave `pinned` with no verdict. A line's fault ends the words a declaration can follow: an
unclosed span ends them at its line's end and a stray closing mark where it stands.

A quotation stands on a line of its path's text where the line holds the quotation's bytes in
one run. A quotation that stands on two lines or more stands, and the report names its lines.

`pinned` holds each record to its own rule of resolution. A quotation of `docs/DECISIONS.md`
or of the other record is read in the working tree, the tree that holds the citing text.
Each other quotation is read in the tree of the commit the record names, from Git's object
store, with replacement objects and lazy fetches off. The tool takes a cited file's object
from the commit's listing (`git ls-tree`) and, where the listing holds the path as a file,
has Git look the same path up as one object name
(`git rev-parse --verify --default COMMIT:PATH`): a path at which the look-up fails or names
another object has
no verdict.
`pinned` reads commits of the project's history, whose trees Git wrote. It lists the tree of
each commit a record names, also where no row cites a path of it, holds the listing to the
form and the order Git writes and each cited file of the listing to Git's own look-up of its
path, and it
runs no object check (`git fsck`) of the commit. Git reads the repository whose `.git`
entry stands at the checkout's top level: its search ends there, whatever `GIT_DIR`, object
directory or alternate object directory the caller's environment names. `pinned` first asks
Git for the top level of the repository it reads (`git rev-parse --show-toplevel`) and has no
verdict where Git names another directory than the checkout's top level or none, as in a bare
repository and at a top level with no repository of its own. It then asks Git whether the
`.git` entry at the top level names a repository (`git rev-parse --resolve-git-dir .git`), a
Git directory or the file of a linked work tree, and has no verdict where it names none: a
repository elsewhere whose `core.worktree` names the top level prints that top level as its
own. Where the path of the directory above the top level holds a colon, the tool adds no entry
of its own to the caller's `GIT_CEILING_DIRECTORIES`, which cannot name such a path, and those
two answers hold the repository to the top level. Each Git child starts without the caller's variables
whose names begin `GIT_TRACE`, and with `GIT_TRACE2`, `GIT_TRACE2_EVENT` and `GIT_TRACE2_PERF`
set to `0`, which turns off a Trace2 target that Git's configuration names, so no trace line
enters the bytes the tool reads. `moved` reads
every quotation in the working tree and reports each one that stands on no line of its path
there.

A working-tree file is opened one part of its path at a time, each without following a link,
so a path that leads through a symbolic link names no file. The tool reads the kind of the last
part ahead of its open and opens a regular file alone. Each directory on the way, the top level
included, needs search permission on Linux and Android, and read permission as well on another
system, where the tool opens it for reading. A path with a part that reads `.git` in letters
of either case, once its trailing dots are taken off, a socket, a FIFO, another special
file and a name longer than the file system takes name no file of the working tree. A link, a
submodule and a file with a NUL byte in its first 8,000 bytes are no text file in either tree,
and no more is an entry of the commit's tree whose object is a tag, a tree or a commit.

The tool holds the bytes of the two records and of one cited file at a time, each of at most
134,217,728 bytes. It reads at most one byte more than that bound of a working-tree file, the
byte that shows a larger file, and it takes a committed
file's size from Git, refuses a larger file ahead of the read of its bytes, and ends that read
one byte past the stated size. A reading keeps at most 1,048,576 line numbers for all its
quotations together and at most 16,777,216 bytes of report lines above the count lines, and
has no verdict past either.

A reading holds for a tree that no other process changes while it runs: the tool reads each
file once, at its own moment, and takes no lock.

Standard output holds, for each record, one line for each fault and each quotation on several
lines, in the order of the record's lines, and then the record's count line:

  RECORD:LINE: PATH at the commit holds "WORDS" on no line
  RECORD:LINE: PATH in the tree holds "WORDS" on lines 13 and 201
  RECORD:LINE: PATH is no text file at the commit: "WORDS"
  RECORD:LINE: "WORDS" follows no path in its section
  RECORD:LINE: "WORDS" follows the record's own path
  RECORD:LINE: a quotation holds no words
  RECORD:LINE: the line ends inside a quotation
  RECORD:LINE: the line ends inside a code span
  RECORD:LINE: a closing quotation mark stands outside a quotation
  RECORD: 2 of 2 quotations stand at commit ID and 1 of 1 in the tree, 0 on more than one line; 0 cells read "not stated"

A line that names several lines is no fault. Each other line above the count line is one. A
nonprintable character of a line is written as its escape.

Exit 0 where no line states a fault. Exit 1 with the report on standard output and one line on
standard error where a line states a fault. Exit 2 with one line on standard error where a
reading has no verdict: a record that is no UTF-8 text file of the tree, under `pinned` a
record with no code span behind the words `read at commit`, with a second one or with a sole
one that is no full commit id, a top level
that Git does not name as the top level of its repository or whose `.git` entry names no
repository, a commit that
Git's object store lacks, a commit whose tree names a path twice or out of Git's order, holds
a file and a directory of one name or holds an entry whose own name has a `/` with no
directory of the tree at the path ahead of the name's last part, a cited file of the listing
at whose path Git's look-up finds another object than the listing gives, or none, a Git
command that fails or answers in another form than the tool reads, a file that cannot be
read or holds more than 134,217,728 bytes, quotations that stand on more than 1,048,576 lines
in all, report lines above the count lines that hold more than 16,777,216 bytes, and on Linux
a start of `pinned` with SIGCHLD
ignored or under `SA_NOCLDWAIT`, where a child's exit cannot be read; `moved` starts no
child. Exit 2 with the usage line and the refusal where the command line is refused. Exit 120
where a write to a stream fails.

A pass of `pinned` shows that each quotation stands on a line of its path where the record says
it was read. It compares the words inside the quotation marks alone: whether a row restates its
places rightly, whether the item a row names holds the quoted line, and whether two quotations
side by side are consecutive lines stay with the reader. A pass of `moved` shows the same of
the working tree. A line of `moved` that ends `on no line` says that the working tree's file
holds the quoted words on no line. Its cause stays with the reader: a change of the cited
line after the record's commit, or a row that misquotes it. The other fault lines of `moved`
say what they say under `pinned`: a path that names no text file, a quotation with no path or
behind the record's own path, and a line that breaks the form. `pinned` needs the record's
commit in the repository's object store, so it has no verdict in a shallow clone that lacks
it.
