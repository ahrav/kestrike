//! The text of the seven programs of the fixture `crates/kestrike/tests/support/build_record/`, which stand in
//! for the outputs of a build: six print a format set, and the owner's refuses every command line. A test
//! target includes this file by path, and a case writes a program from [`text`] into a directory of its own.
//! A program that prints a set reads the fixture's `rows` beside itself, so a case that starts one lays the
//! rows there. The fixture's `record`, written by hand, names each output by the SHA-256 that
//! `/usr/bin/sha256sum` prints for the program's text, and the cases hold each written program to that
//! digest, so a text below changes only with the record.

/// The program of each of the six outputs that print a set, with `NAME` at the two places where a program
/// names its output: in its opening comment and in its answer to `--version`.
const PRINTING: &str = r#"#!/bin/sh
# A stand-in for the output NAME of a build, for the cases of the tool `build-record`
# and of `kestrike-inspect formats built`. It answers the two words the writer starts an output
# with: `--version` prints the name and the commit of the cases' scratch repository, and
# `format-set` prints a set under this file's own SHA-256 with the rows of `rows` beside it.
case "$#:$1" in
1:--version)
    echo 'NAME 4203e75750356301cee51d23affda72c71fe6414'
    ;;
1:format-set)
    digest=$(/usr/bin/sha256sum "$0") || exit 2
    echo 'format-set=1'
    echo "executable-sha256=${digest%% *}"
    while IFS= read -r row; do
        printf '%s\n' "$row"
    done < "${0%/*}/rows"
    ;;
*)
    exit 2
    ;;
esac
"#;

/// The program of the output `kestrike-owner`, which prints no set: it refuses every command line.
const OWNER: &str = r#"#!/bin/sh
# A stand-in for the output kestrike-owner of a default build, for the cases of the tool
# `build-record` and of `kestrike-inspect formats built`. It refuses every command line as that
# build does: one line on standard error, nothing on standard output and status 2.
echo 'kestrike-owner: refused: this build constructs no host gate' >&2
exit 2
"#;

/// The text of the program that stands in for the output `name`: [`OWNER`] for `kestrike-owner`, and for
/// each other name [`PRINTING`] under that name.
pub fn text(name: &str) -> String {
    match name {
        "kestrike-owner" => OWNER.to_owned(),
        _ => PRINTING.replace("NAME", name),
    }
}
