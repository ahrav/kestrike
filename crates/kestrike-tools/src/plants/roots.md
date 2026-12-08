Print the root of each test target of one crate of a tree, as Cargo names it.

positional arguments:
  TREE        the top of a tree: a checkout, or an extracted part of one; a
              relative TREE is taken from the invoking directory
  CRATE       the crate's directory, as a path relative to TREE

options:
  -h, --help  show this help and exit

The tool starts `cargo metadata --no-deps --format-version 1 --offline
--manifest-path TREE/CRATE/Cargo.toml` in the invoking directory, with the
`cargo` of the caller's `PATH`, under a limit of 60 seconds. It gives Cargo
TREE as `CARGO_HOME`: Cargo ends its search for a workspace root at its home,
so the manifests it reads are TREE's own, wherever TREE stands. Cargo reads
manifests and lists directories for this answer; it reads no lock file and no
registry and writes no file.

The tool trusts the invoking directory and TREE. Cargo and rustup read their
configuration and toolchain files from the invoking directory and the
directories above it, as for every Cargo call made there, and the `cargo`
that answers is the one that directory and the caller's environment select.
Cargo reads a `config.toml` at TREE's top as its home's configuration. The
directories above TREE are read by neither.

Standard output takes one line, a JSON object: for each target of kind `test`
that Cargo lists for the crate, the target's name with `[ROOT, STARTS]`. ROOT
is the target's `src_path` as a path relative to TREE, each `.` and `..` step
taken by the text. A target whose root lies outside TREE is left out. STARTS
is true where ROOT is a regular file and the path Cargo names resolves to ROOT
itself. Cargo leaves out a target whose table names no `path` and that has two
default roots or none.

`plants-due` of `scripts/rust-lane.sh` asks this from the checkout's top, for
the checkout and for the merge base's tree, and walks a plant's proof from the
root of the target its record names where STARTS is true.

Exit 0: the object is printed. Exit 1, with one line on standard error: Cargo
could not be started, ran past the limit, exited with another code than 0, or
printed what is no answer of this form. Exit 2: a refused command line, a
TREE that is no directory, a CRATE whose manifest's path is absolute, holds a
`..` step or leads through a link out of TREE, or a host that is not Linux.
Exit 120: standard output refused the line.
