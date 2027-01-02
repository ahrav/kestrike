# 2027-01-02. The header digest script holds its caller's words, its driver's own line and each header to its table, beside the listing

`crates/spdk-sys/native/header-digest.sh` reads three texts that it does
not write: the words its caller hands it behind the include root, what
`cc` says of itself, and the listing `cc` writes. Its table held the
listing to one closed form. It now holds all three, and each header that
goes into the digest, and refuses everything outside the table by a row,
ahead of the digest. Every row below turns more away than the script did,
and none lets in what it refused.

This adds to the entry of 2026-12-28 under "Install records" in
[Decisions](../DECISIONS.md) that opens "`crates/spdk-sys/native/header-digest.sh`
starts its compiler as the shim's compile starts". That entry stays as
written, and so does the entry of 2026-12-15 on the header digest. The
words quoted below are that entry's, where the script now does more.

**Row C2: the caller's words are a closed set of three forms.** Behind the
include root the script takes `-I` and a path that opens with `/`, in one
word; the word `-include` and the word behind it, which is not empty,
opens with neither `-` nor `@` and holds no component `.` or `..`; and a
word that opens with `-m` and goes on. These are the forms of the flags
that an install of the seven records prints. Every other word is refused
by the word, ahead of the first start of `cc`. The entry lists what the
script refused of the words, "a flag that forces a file in by another
spelling (`--include`, `-imacros`, `--imacros`, a word that opens with
`-Wp,`, `-Xpreprocessor`, a response file in every place among the flags)
and flags that end in `-include` with no name", and names as a limit
that the script refuses "the other spellings it names, and no other way
in which a driver takes a file". The row refuses each word of that list
and every word outside the three forms.
Reason: a list of the spellings to refuse misses the next one. Under the
list the script gave a digest for `-isystem` and a directory, for `-I`
and its path in two words and for a relative `-I`, each a search
directory that row L7's look for the crate's two names does not reach,
and for `-include ./<file>`, which GCC lists under the word's spelling,
so that the stream held one header under a second name and the digest
was another than the one of the plain word.

**Row D1: the driver writes GCC's line of itself.** `cc -v` exits 0 and
writes on standard error a line that opens with `gcc version `. Row L1,
which asks the driver to preprocess three names, stands beside it: each
of the two refuses a driver that the other takes. The entry's limit "a
driver that answers as GCC and lists otherwise is read as GCC" stands
for a driver that passes both rows.

**Rows L2, L3 and L4 each hold one form more.** No name behind the rule's
target ends in a colon: GCC writes every target ahead of the rule's
colon, so such a word ends a second list of targets. Each line behind
the rule's first opens with a space, as GCC writes it. And the count of
row L2 gives each line its line feed, so a listing of the bound's bytes
whose last line ends in none is one above the bound.

**Row L7 looks in every directory of the words.** The script refuses an
include root, and each directory that an `-I` of the words names, that
holds a `bindings.h` or a `shim.h`. The entry names as a limit that this
refusal "looks at the include root alone". Reason: `regenerate.sh`
searches each of those directories ahead of `native/` and the digest's
compile and the shim's search `native/` first, so for such a name the
two orders read two files, whichever of the directories holds the second.

**Row H1: a header holds no NUL byte and is empty or ends in a line
feed.** The digest is the SHA-256 of one stream: for each header its
path below the include root, a NUL byte and its bytes, with no length of
a header. A path holds no NUL byte and no line feed, by rows L5 and L4.
So where each header's bytes hold no NUL byte and are empty or end in a
line feed, the stream reads back in one way alone: the bytes between two
NUL bytes are one header's bytes up to their last line feed and, behind
it, the next header's path. The script refuses a listed header outside
that form by its path, ahead of the digest. Reason: without the row a
header that holds a second header's name record and bytes behind its
own, and a header whose last line reads with the next header's path,
each gave the stream of another set of headers, and both sets had one
digest. With it, two sets of headers that the script takes have one
stream only where they are one set, so an install whose headers differ
from a record's by a path or by a byte, with the quoted lead replaced,
has another stream than the record's. The row reads each header's file: the replacement of
`--prefixes` puts neither byte into a header, since a prefix holds
neither.

The header digest of an install that the script takes is the one it was:
no line that hashes changed.

What it costs. Three kinds of word that gave a digest are refused: the
joined `-include<file>`, a search directory in another spelling than
`-I/<path>`, as `--include-directory=`, and every further word, a `-D`
among them, so an install whose metadata prints such a word has no
digest until a decision widens row C2. A header of the install whose own
name ends in a colon is refused, and so is one that holds a NUL byte or
whose last line ends in no line feed. Row L7 reads the directory and not
the listing: it refuses an install whose directory holds a `bindings.h`
or a `shim.h` that no header includes. And the script reads each header
a second time, for row H1.

Not shown. The rows were run on an aarch64 host under GCC 11 over
stand-in installs and stand-in drivers, and over one pinned install:
each header of its listing meets row H1, and its digest by its record's
prefix is the record's. No run read the headers of an install of the
other six records. Neither driver row proves who made the driver. The
digest tells two streams apart as far as SHA-256 does.

Rejected:

- The list of spellings beside the closed set. Row C2 refuses each word
  of the list, so the list would state nothing.
- One driver row. A driver that preprocesses as GCC and writes another
  line for `cc -v`, and one that writes GCC's line and preprocesses as
  Clang, each pass one of the two.
- A refusal of every listing that ends in no line feed. The script gave
  such a listing below the bound a digest, and still does.
- A look for every file of `native/` in the directories of the words.
  Row L7 lets a listing name two files of `native/` and no third, so the
  two names are the whole of it.
- A length of each header in the stream. It would give every install
  another digest than its record holds.
