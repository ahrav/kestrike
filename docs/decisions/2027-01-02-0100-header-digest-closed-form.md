# 2027-01-02. The header digest script holds its caller's words and its driver's own line to its table, beside the listing

`crates/spdk-sys/native/header-digest.sh` reads three texts that it does
not write: the words its caller hands it behind the include root, what
`cc` says of itself, and the listing `cc` writes. Its table held the
listing to one closed form. It now holds all three and refuses
everything outside the table by a row, ahead of any read of a header.
The script turns more away than the entry of 2026-12-28 states and lets
nothing in that it turned away before.

This adds to the entry of 2026-12-28 under "Install records" in
[Decisions](../DECISIONS.md) that opens "`crates/spdk-sys/native/header-digest.sh`
starts its compiler as the shim's compile starts". That entry stays as
written, and so does the entry of 2026-12-15 on the header digest. The
words quoted below are that entry's, where the script now does more.

**Row C2: the caller's words are a closed set of three forms.** Behind the
include root the script takes `-I` joined with a path that opens with
`/`, in one word; the word `-include` and the word behind it, which is
not empty, opens with neither `-` nor `@` and holds no component `.` or
`..` and no empty component, the one behind a last slash among them,
while the one slash that opens an absolute name parts no component; and
a word that opens with `-m` and goes
on. These are the forms of the flags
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
writes on standard error at most 64 KiB, a working value, with a line
among them that opens with `gcc version `. The read ends one byte past
that bound, as the listing's does past its own, so the script keeps and
prints no more of what a driver wrote, and a driver that wrote more is
refused by the bound. A NUL
byte of what the driver wrote is read as a dollar sign, as in the
listing, so a line that such a byte parts is not GCC's. Row L1,
which asks the driver to preprocess three names, stands beside it: each
of the two refuses a driver that the other takes. The entry's limit "a
driver that answers as GCC and lists otherwise is read as GCC" stands
for a driver that passes both rows.

**Rows L2, L3 and L4 each hold one form more.** No word behind the rule's
target ends in a colon: GCC writes every target ahead of the rule's
colon, so such a word ends a second list of targets. A colon inside a
name is not judged, as the script did not judge it: an install under a
prefix that holds one, and a system header under such a path, are
listed so, and an install that moved there alone has the digest it had.
Each line behind
the rule's first opens with a space, as GCC writes it. And the count of
row L2 gives each line its line feed, so a listing of the bound's bytes
whose last line ends in none is one above the bound.

**Row L6 holds a forced file to the include root by its whole name.** The
listing does not say which of its names a word forced in, so the row
judges every listed name that is a forced word or ends in a slash and
one, a header that another header includes under that name among them.
Such a name that opens with the root and goes on through a component
`..` is refused as outside it, whether the path leaves the root, as a
file of a search directory `<root>/../vendor` does, or stays inside it,
as `<root>/spdk/../config.h` does. A listed name that matches no forced
word is not judged for a `..` and is hashed at the path the listing
gives, as the script hashed it.

**Row L7 looks in every directory of the words.** The script refuses an
include root, and each directory that an `-I` of the words names, that
holds a `bindings.h` or a `shim.h`. The entry names as a limit that this
refusal "looks at the include root alone". Reason: `regenerate.sh`
searches each of those directories ahead of `native/` and the digest's
compile and the shim's search `native/` first, so for such a name the
two orders read two files, whichever of the directories holds the second.
The build script names the include root to Cargo and no further
directory of the flags by itself. A header of either name that comes to
stand in such a directory reruns the script where the directory lies
inside a tree that the script names, the include root's among them, and
elsewhere the row judges it at the script's next run.

The header digest of an install that the script takes is the one it was:
no line that hashes changed. The digest claims what the two entries
state and no more: it holds an install to the stream of its headers'
names and bytes, and two sets of headers of one stream digest alike.

What it costs. Three kinds of word that gave a digest are refused: the
joined `-include<file>`, a search directory in another spelling than
`-I/<path>`, as `--include-directory=`, and every further word, a `-D`
among them, so an install whose metadata prints such a word has no
digest until a decision widens row C2, and the build's message for an
install with no record says so beside its advice to run `regenerate.sh`.
A header of the install whose own
name ends in a colon is refused, and so is a forced file that a search
directory beside the include root holds, and a header that the listing
names through a `..` where its name is a forced word or ends in a slash
and one. Row L7 reads the directory and
not the listing: it refuses an install whose directory holds a
`bindings.h` or a `shim.h` that no header includes.

Not shown. The rows were run on an aarch64 host under GCC 11 over
stand-in installs and stand-in drivers, and over one pinned install,
whose listing names no file with a colon and none through a component
`..`, and whose digest by its record's prefix is the record's. A prefix
that holds a colon was run through the script alone, over a stand-in
install and over a copy of the pinned install's headers, which has the
record's digest there, and through no build. No run
took the digest of an install of the other six records. Neither driver
row proves who made the driver.

Rejected:

- The list of spellings beside the closed set. Row C2 refuses each word
  of the list, so the list would state nothing.
- One driver row. A driver that preprocesses as GCC and writes another
  line for `cc -v`, and one that writes GCC's line and preprocesses as
  Clang, each pass one of the two.
- A refusal of every listing that ends in no line feed. The script gave
  such a listing below the bound a digest, and still does.
- A refusal of every listed name that goes through a component `..`.
  The script gave an install with such a header a digest, and still
  does.
- A refusal of every listed name that holds a colon, since Make reads a
  colon inside a word as the end of a list of targets. An install that
  moved under a path with a colon would lose the digest it had, and the
  texts on a move of an install promise that the same headers under
  another prefix pass.
- A look for every file of `native/` in the directories of the words.
  Row L7 lets a listing name two files of `native/` and no third, so the
  two names are the whole of it.
