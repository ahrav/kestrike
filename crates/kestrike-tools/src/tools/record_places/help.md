Check that each quotation of the durability and assumptions records stands in the file it cites.

Usage:
  record-places pinned
  record-places moved

The records are `docs/durability-guarantees.md` and `docs/storage-assumptions.md` under the
checkout's top level, which `scripts/tool.sh` sets to its own checkout. Both readings take the
records from the working tree.

The form of a record. On a line, a code span runs from a backtick to the next backtick, and a
quotation runs from a straight quotation mark to the next one, or from an opening curved mark
to the next closing curved mark. The span that opens first holds every mark inside it as text,
so a quotation keeps its backticks and a quotation in curved marks keeps its straight marks. A
code span names a path where it holds two or more parts joined by `/`, each of ASCII letters,
digits, `.`, `_` and `-` and none of them `.` or `..`. A quotation is a place of the path named
last before it in its section; a line that starts with `#` starts a section. The quotation
`not stated` is the record's own word for a cell and is counted apart. The record names the
commit its places were read at once, as a code span of a full commit id, in either case, behind
the words `read at commit`, with any white space between them, a line break included. Each code
span behind those words is a declaration: a second one, and a sole one that is no full commit
id, leave `pinned` with no verdict.

A quotation stands on a line of its path's text where the line holds the quotation's bytes in
one run. A quotation that stands on two lines or more stands, and the report names its lines.

`pinned` holds each record to its own rule of resolution. A quotation of `docs/DECISIONS.md`
or of one of the two records is read in the working tree, the tree that holds the citing text.
Each other quotation is read in the tree of the commit the record names, from Git's object
store, with replacement objects and lazy fetches off and with the repository found from the
checkout's top level, whatever `GIT_DIR` or object directory the caller's environment names. `moved` reads every quotation in the
working tree and reports each place that tree no longer holds.

A working-tree file is opened one part of its path at a time, each without following a link,
so a path that leads through a symbolic link names no file. A path with a part `.git`, in either
case, a socket, another special file and a name longer than the file system takes name no file
of the working tree. A link, a submodule and a file with a NUL byte in its first 8,000 bytes are
no text file in either tree, and no more is an entry of the commit's tree whose object is no blob.

Standard output holds, for each record, one line for each fault and each quotation on several
lines, in the order of the record's lines, and then the record's count line:

  RECORD:LINE: PATH at the commit holds "WORDS" on no line
  RECORD:LINE: PATH in the tree holds "WORDS" on lines 13 and 201
  RECORD:LINE: PATH is no text file at the commit: "WORDS"
  RECORD:LINE: "WORDS" follows no path in its section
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
record that names no commit, a second one or a span that is no full commit id, a commit that Git's object store lacks, a Git
command that fails or answers in another form than the tool reads, a file that cannot be
read or holds more than 134,217,728 bytes, and on Linux a start of `pinned` with SIGCHLD ignored or
under `SA_NOCLDWAIT`, where a child's exit cannot be read; `moved` starts no child. Exit 2 with the usage line and the refusal where the
command line is refused. Exit 120 where a write to a stream fails.

A pass of `pinned` shows that each quotation stands on a line of its path where the record says
it was read. It compares the words inside the quotation marks alone: whether a row restates its
places rightly, whether the item a row names holds the quoted line, and whether two quotations
side by side are consecutive lines stay with the reader. A pass of `moved` shows the same of
the working tree, and a fault of `moved` says that a cited line changed after the record's
commit, not that the row is wrong. `pinned` needs the record's commit in the repository's
object store, so it has no verdict in a shallow clone that lacks it.
