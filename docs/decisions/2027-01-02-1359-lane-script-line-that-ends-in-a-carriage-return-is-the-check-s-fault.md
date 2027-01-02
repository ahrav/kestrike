# 2027-01-02. `select-tests check` credits the lane script only from a text in which no line ends in a carriage return, and reads a converted checkout as its commit's text

The rule, by name: NO-CREDIT-FOR-A-RETURN. `bash scripts/tool.sh select-tests
check` credits a name, a command or a list of `scripts/rust-lane.sh` only from
bytes that the lane would run. `lane_text` of
`crates/kestrike-tools/src/selector/check.rs` gives the script's text to the
reader of its placed names (`script_names`), once for each run of the check,
a fault included:

1. **Which text is read.** Where the file's bytes are the text of
   `HEAD:scripts/rust-lane.sh` with one carriage return ahead of each line
   feed, as a checkout that converts line ends writes it, the check reads
   `HEAD`'s text. In every other case it reads the file's own bytes.
2. **What is a fault.** A line of the text read that ends in a carriage
   return, the last line with no line feed behind it among them. The check
   exits 2 with one line that names the first such line and says to check an
   unconverted worktree, and it gives no name, no command and no list of the
   script any credit.
3. **A carriage return inside a line** is a character of its line, as before:
   it closes no quote, and a `#` behind it starts no comment.

This narrows the entry of [Decisions](../DECISIONS.md) of 2026-12-28 that
opens "The reader of the lane script's placed names". That entry admits every
script whose line feeds each have a carriage return directly ahead of them,
and names as a limit that the reader does not tell a script that a checkout
converted from one that its commit holds so. Such a script is now read only
where it is the commit's own text with one carriage return ahead of each line
feed and no other difference. The entry's words stand as written. What it
says must stay refused stays refused, now by the fault: a Cargo test command
or a closed list that a commit holds with CR LF in a script of line feeds.

Reason: Bash hands a carriage return on with the word it ends, so the lane
runs no test by a name that carries one. The reader took a carriage return
off every line of a file whose line feeds each had one, and asked no commit.
So it placed a name on three scripts that the lane does not run so:

- a script that its commit holds with a carriage return ahead of every line
  feed, where the name is a command's last word;
- a file of such pairs that names a test which its commit never names;
- a file that adds a carriage return at each bare line feed of a commit that
  holds one on the name's line, where the reader took the commit's own off.

What a caller sees:

- A converted checkout of a commit whose script holds line feeds alone reads
  as before, with the same names placed.
- Each of the three scripts above is the fault, and so is a staged text that
  the file converts: the index is not read.
- In a script of line feeds, a line that ends in CR LF was read with the
  carriage return as its last character, so a name on it was refused by
  itself and a line with no name passed. It is the fault now, whatever the
  line holds. The same holds for a second carriage return ahead of a line
  feed and for a last line that ends in one.
- The four rules behind the reader, those of `failover_unit`, `host`,
  `storage_unit` and `cell_unit`, judge one read of the script, where each
  made its own.

Git is asked only for a file that holds a line feed and a carriage return
directly ahead of each one: one `git cat-file blob` of the path at `HEAD`,
which is stopped behind more bytes than the file's own read admits. Where it
gives no text, because the top is no repository, `HEAD` names no commit or
the commit holds no such file, the file's own bytes are read, and the fault
holds Git's sentence.

The entry of 2026-12-26 that opens "The measure tick's rule of" stands as it
is. That rule credits no name, no command and no list: it refuses a line that
names the variable outside the clearing lines, and a carriage return can make
it refuse more and lets no line set the variable unseen.

Limits:

- The file is held to `HEAD` alone. An edit of the lane script in a converted
  checkout is the fault until a commit holds it.
- The file and `HEAD` are read one behind the other. A commit that lands
  between the two reads leaves a file that no conversion explains, which is
  the fault.
- A line that ends in a carriage return is the fault also where it holds no
  name: a comment and an empty line among them.
- The other readers of the lane script keep their rules: the measure tick's
  rule, the receipt verifier and the word `unheld` of `lane-read`.
