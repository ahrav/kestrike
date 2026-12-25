//! The two languages the header is valid as, for the targets that compile
//! against it: each language's compiler and words, the words that make a
//! warning an error, the header's directory, its text without comments, and
//! a compile that reports the compiler's refusal.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::shipped;

/// The two languages the header is valid as: the host's compiler for each,
/// and the words that select the language and its standard.
pub const LANGUAGES: [(&str, [&str; 3]); 2] = [
    ("cc", ["-x", "c", "-std=c11"]),
    ("c++", ["-x", "c++", "-std=c++17"]),
];

/// The words under which a warning, a pedantic one among them, is an error.
pub const STRICT: [&str; 4] = ["-pedantic", "-Wall", "-Wextra", "-Werror"];

/// The directory of the header, which a program names to its compiler.
pub fn include() -> PathBuf {
    shipped::crate_dir().join("include")
}

/// `header` without its block comments, the one kind the header writes: a
/// space stands for the text from each `/*` to the next `*/`, as a compiler
/// reads a comment. A header that holds `//` is refused, since a compiler
/// reads no comment mark behind one and this reader would; and one that
/// holds `%:`, a compiler's other spelling of the `#` that opens a
/// directive, so no directive stands where a reader of `#` lines passes it.
pub fn uncommented(header: &str) -> Result<String, String> {
    let pieces = header.split("/*");
    let code = pieces.map(|piece| piece.split_once("*/").map_or(piece, |(_, code)| code));
    let rules = [
        ("//", "takes block comments alone"),
        ("%:", "opens a directive with `#` alone"),
    ];
    match rules.into_iter().find(|(mark, _)| header.contains(mark)) {
        Some((mark, rule)) => Err(format!("a `{mark}` in the header, which {rule}")),
        None => Ok(code.collect::<Vec<_>>().join(" ")),
    }
}

/// Compiles `source` alone with `compiler` under `language`'s words and
/// [`STRICT`], with the header's directory named and no output file, and
/// returns the compiler's own words where it refused the source.
///
/// # Panics
///
/// Panics, naming the compiler, where it does not start, and where it ended
/// with no exit status of its own: a compiler that a signal ended refused
/// no source.
pub fn compiled(compiler: &str, language: &[&str], source: &Path) -> Result<(), String> {
    let run = Command::new(compiler)
        .args(language)
        .args(STRICT)
        .arg("-I")
        .arg(include())
        .arg("-fsyntax-only")
        .arg(source)
        .output()
        .unwrap_or_else(|error| panic!("{compiler} did not start: {error}"));
    let code = run.status.code();
    assert!(
        code.is_some(),
        "{compiler} ended with no exit status: {}",
        run.status
    );
    match run.status.success() {
        true => Ok(()),
        false => Err(String::from_utf8_lossy(&run.stderr).into_owned()),
    }
}
