Print the root of each test target of one crate of a tree, as Cargo names it.

positional arguments:
  TREE        the top of a tree: a checkout, or an extracted part of one; a
              relative TREE is taken from the invoking directory
  CRATE       the crate's directory, as a path relative to TREE

options:
  -h, --help    show this help and exit
  --cargo PATH  the Cargo that answers, by its absolute path; an empty PATH
                is a caller that found none

The first `--` ends the options wherever it stands and is no argument: TREE
and CRATE behind it are taken as written, a later `--` among them.

The tool starts `cargo metadata --no-deps --format-version 1 --offline
--manifest-path TREE/CRATE/Cargo.toml` in the invoking directory, with the
file `--cargo` names and no search of `PATH`, under a limit of 60 seconds. It
gives Cargo TREE as `CARGO_HOME`, and Cargo ends its search for a workspace
root at its home. For a CRATE below TREE's top the manifests Cargo reads are
therefore TREE's own, wherever TREE stands, unless the crate's manifest names
a directory above TREE in `package.workspace`, which sends Cargo there. For a
CRATE that is TREE's top the search starts in the directory above TREE and
goes on upward. In those two layouts Cargo reads manifests above TREE: one
that it refuses leaves no answer, and the tool refuses an answer whose
`workspace_root` lies outside TREE. Cargo reads manifests and lists
directories for this answer; it reads no lock file and no registry and writes
no file.

The tool trusts the invoking directory and TREE. Cargo and rustup read their
configuration and toolchain files from the invoking directory and the
directories above it, as for every Cargo call made there; a Cargo named by
its toolchain's own path reads no toolchain file.
Cargo reads a `config.toml` at TREE's top, or a `config` of the older name,
as its home's configuration. Outside the two layouts above, a directory above
TREE is read by neither unless it is the invoking directory or one above that.

Standard output takes one line, a JSON object: for each target of kind `test`
that Cargo lists for the crate, the target's name with `[ROOT, STARTS]`. ROOT
is the target's `src_path` as a path relative to TREE, each `.` and `..` step
taken by the text. A target whose root lies outside TREE is left out. STARTS
is true where ROOT is a regular file and the path Cargo names resolves to ROOT
itself. Cargo leaves out a target whose table names no `path` and that has two
default roots or none.

`plants-due` of `scripts/rust-lane.sh` asks this from the checkout's top, for
the checkout and for the merge base's tree, with the Cargo that
`RUSTUP_AUTO_INSTALL=0 rustup which --toolchain "$STABLE" cargo` names, and
walks a plant's proof from the root of the target its record names where
STARTS is true.

Exit 0: the object is printed. Exit 1, with one line on standard error: the
caller named no Cargo, or Cargo could not be started, ran past the limit,
exited with another code than 0, printed what is no answer of this form, or
named a workspace root outside TREE.
Exit 2: a refused command line, a `--cargo` that is no absolute path, a TREE
that is no directory, a CRATE whose manifest's path is absolute, holds a
`..` step or leads through a link out of TREE, or a host that is not Linux.
Exit 120: standard output refused the line.
