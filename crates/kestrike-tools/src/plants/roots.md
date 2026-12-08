Print the root of each test target of one crate of a tree, as Cargo names it.

positional arguments:
  TREE        the top of a tree: a checkout, or an extracted part of one
  CRATE       the crate's directory, as a path relative to TREE

options:
  -h, --help  show this help and exit

The tool starts `cargo metadata --no-deps --format-version 1 --offline
--manifest-path TREE/CRATE/Cargo.toml` in TREE, with the `cargo` of the
caller's `PATH`, under a limit of 60 seconds. It gives Cargo TREE as
`CARGO_HOME`: Cargo ends its search for a workspace root and for
configuration at its home, so the answer comes from TREE's files alone,
wherever TREE stands, and the configuration of the caller's own Cargo home
stays unread. Cargo reads manifests and lists directories for this answer; it
reads no lock file and no registry and writes no file.

Standard output takes one line, a JSON object: for each target of kind `test`
that Cargo lists for the crate, the target's name with `[ROOT, STARTS]`. ROOT
is the target's `src_path` as a path relative to TREE, each `.` and `..` step
taken by the text. A target whose root lies outside TREE is left out. STARTS
is true where ROOT is a regular file and the path Cargo names resolves to ROOT
itself, so every step of it is a directory of TREE and the file is no link.
Cargo leaves out a target whose table names no `path` and that has two
default roots or none.

`plants-due` of `scripts/rust-lane.sh` asks this for the checkout and for the
merge base's tree, and walks a plant's proof from the root of the target its
record names where STARTS is true.

Exit 0: the object is printed. Exit 1, with one line on standard error: Cargo
could not be started, ran past the limit, exited with another code than 0, or
printed what is no answer of this form. Exit 2: a refused command line, a
TREE that is no directory, or a CRATE that is absolute or holds a `..` step.
Exit 120: standard output refused the line.
