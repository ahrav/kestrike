//! The modules that the tools crate's build script declares, as a reader of sources finds them.
//!
//! `crates/kestrike-tools/build.rs` lists `src/tools/` and `tests/` of its package and writes one
//! module declaration for each entry into a file of `OUT_DIR`, `tools.rs` and `cases.rs`, which
//! `src/tools/mod.rs` and `tests/tools.rs` include. No checkout holds those two files, so a walk
//! of the sources reaches no tool's module and no case of the test executable `tools`. [`spliced`]
//! puts the declarations the script writes in the place of each of the two includes, and [`list`]
//! restates the script's rule for the entries of one directory, with the script's own three
//! parameters and its refusals. The script and this file hold one rule, so an edit of either
//! changes both: a case of this module holds the declarations to the files the script wrote for
//! the build under test, and no case holds the keyword lists or the refusals to each other.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::compiled;
use crate::ownership::PathError;
use crate::rust_text::code;

/// One module of a listed directory: `id` is the module's name and `root` the path of its source
/// file under the directory as the caller names it, `<id>.rs` for a file entry and `<id>/mod.rs`
/// for a directory entry.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Module {
    pub id: String,
    pub root: String,
}

/// The strict and reserved keywords of edition 2024 that match `[a-z][a-z0-9_]*`, which the build
/// script refuses as module names.
const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

fn refused(path: &Path, reason: String) -> PathError {
    PathError::new(path, io::Error::new(io::ErrorKind::InvalidData, reason))
}

fn is_module_name(id: &str) -> bool {
    let mut bytes = id.bytes();
    bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// `list` returns the modules the build script declares for `directory`, in ascending order of
/// their entry names' bytes: the script's `list`, with its parameters. `skip` names the one entry
/// left out, the file that includes the declarations, and `taken` the module names that file
/// reserves. An entry whose name starts with `.` is passed over, and so is every entry that is
/// neither a directory, a link to one, nor named `*.rs`. Each other entry is a module: a regular
/// file `<id>.rs`, or a directory `<id>/` that holds a regular file `mod.rs`, where `<id>` matches
/// `[a-z][a-z0-9_]*`.
///
/// # Errors
///
/// `list` returns the listing's or a status lookup's error with its path, and an `InvalidData`
/// error with the entry's path and the script's reason for the first entry, in the order of the
/// names, that the script refuses: a name outside UTF-8, a link, a directory with no regular file
/// `mod.rs`, an entry that is neither a regular file nor a directory, a module name outside the
/// pattern, a keyword or a name of `taken`, and a file beside the directory of the same module.
/// A `directory` whose path is outside UTF-8 is refused the same way, since the script names each
/// root as text.
pub(super) fn list(directory: &Path, skip: &str, taken: &[&str]) -> Result<Vec<Module>, PathError> {
    let Some(prefix) = directory.to_str() else {
        let reason = "the build script names each module's root as UTF-8 text";
        return Err(refused(directory, reason.to_owned()));
    };
    let failed = |error| PathError::new(directory, error);
    let mut names = Vec::new();
    for entry in fs::read_dir(directory).map_err(failed)? {
        let name = entry.map_err(failed)?.file_name();
        if name != skip {
            names.push(name);
        }
    }
    names.sort_unstable();
    let mut modules: Vec<Module> = Vec::new();
    for name in names {
        let bytes = name.as_encoded_bytes();
        if bytes.starts_with(b".") {
            continue;
        }
        let path = directory.join(&name);
        let kind = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata.file_type(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(PathError::new(&path, error)),
        };
        let linked_directory = kind.is_symlink()
            && !bytes.ends_with(b".rs")
            && match fs::metadata(&path) {
                Ok(to) => to.is_dir(),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    false
                }
                Err(error) => return Err(PathError::new(&path, error)),
            };
        if !(bytes.ends_with(b".rs") || kind.is_dir() || linked_directory) {
            continue;
        }
        let refuse = |reason: &str| {
            let form = format!(
                "{reason}; a directory, a link to one or a `*.rs` entry of {prefix} is a regular \
                 file <id>.rs or a directory <id>/ that holds a regular file mod.rs, with <id> \
                 matching [a-z][a-z0-9_]*"
            );
            refused(&path, form)
        };
        let Ok(name) = name.into_string() else {
            return Err(refuse("the name is not UTF-8"));
        };
        let (id, root) = if kind.is_symlink() {
            return Err(refuse("a link"));
        } else if kind.is_dir() {
            let root = format!("{prefix}/{name}/mod.rs");
            match fs::symlink_metadata(&root) {
                Ok(metadata) if metadata.is_file() => (name, root),
                Err(error) if error.kind() != io::ErrorKind::NotFound => {
                    return Err(PathError::new(Path::new(&root), error));
                }
                _ => return Err(refuse("a directory that holds no regular file mod.rs")),
            }
        } else if let (true, Some(id)) = (kind.is_file(), name.strip_suffix(".rs")) {
            (id.to_owned(), format!("{prefix}/{name}"))
        } else {
            return Err(refuse("neither a regular file nor a directory"));
        };
        if !is_module_name(&id) {
            return Err(refuse("the module name is outside [a-z][a-z0-9_]*"));
        }
        if KEYWORDS.contains(&id.as_str()) || taken.contains(&id.as_str()) {
            return Err(refuse(&format!(
                "the module name is a Rust keyword or one of {taken:?}, which the build reserves"
            )));
        }
        // `<id>` and `<id>.rs` sort side by side, since `.` sorts below every byte of a name.
        if modules.last().is_some_and(|last| last.id == id) {
            return Err(refuse(&format!(
                "a file beside the directory {id}/ of the same module"
            )));
        }
        modules.push(Module { id, root });
    }
    Ok(modules)
}

/// One file the build script generates: `includer` is the file of the package that includes it,
/// `directory` the directory the script lists for it, with `skip` and `taken` as it passes them to
/// its `list`, and `public` whether it declares each module `pub`.
struct Generated {
    file: &'static str,
    includer: &'static str,
    directory: &'static str,
    skip: &'static str,
    taken: &'static [&'static str],
    public: bool,
}

/// The tools package's directory below a checkout's top, which the build script holds as `PLACE`.
const PACKAGE: &str = "crates/kestrike-tools";

const GENERATED: [Generated; 2] = [
    Generated {
        file: "tools.rs",
        includer: "src/tools/mod.rs",
        directory: "src/tools",
        skip: "mod.rs",
        taken: &["std", "tests"],
        public: true,
    },
    Generated {
        file: "cases.rs",
        includer: "tests/tools.rs",
        directory: "tests",
        skip: "tools.rs",
        taken: &["std", "tools"],
        public: false,
    },
];

/// The include of a generated file at a line's start; group 1 is the file's name in `OUT_DIR`.
static INCLUDE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(r#"(?m)^[ \t]*include!\(concat!\(env!\("OUT_DIR"\), "/([a-z]+\.rs)"\)\);"#)
});

impl Generated {
    /// The package directory of `path` where `path` is this file's includer in a tools package.
    fn package(&self, path: &Path) -> Option<PathBuf> {
        let includer = Path::new(PACKAGE).join(self.includer);
        let above = Path::new(self.includer).components().count();
        path.ends_with(includer)
            .then(|| path.ancestors().nth(above).map(Path::to_owned))
            .flatten()
    }

    /// The declarations the script writes into this file for `package`: for each module of the
    /// listed directory, a `#[path]` line that holds the module's root as a string literal and a
    /// `mod` line.
    fn declarations(&self, package: &Path) -> Result<String, PathError> {
        let directory = std::path::absolute(package.join(self.directory))
            .map_err(|error| PathError::new(package, error))?;
        let visibility = if self.public { "pub " } else { "" };
        let mut text = String::new();
        for module in list(&directory, self.skip, self.taken)? {
            let literal = format!("{:?}", module.root);
            // The walk reads the text between a path attribute's quotes as the path itself.
            if literal[1..literal.len() - 1] != module.root {
                let reason = "the module's root holds a character that a string literal escapes";
                return Err(refused(Path::new(&module.root), reason.to_owned()));
            }
            text.push_str(&format!(
                "#[path = {literal}]\n{visibility}mod {};\n",
                module.id
            ));
        }
        Ok(text)
    }
}

/// `spliced` returns `text`, the source of the file at `path`, with each include of a file the
/// tools crate's build script generates replaced by the module declarations the script writes
/// there. An include counts where it stands in code at a line's start, in the one file of a
/// tools package, `crates/kestrike-tools` under any top, that includes that generated file:
/// `src/tools/mod.rs` for `tools.rs` and `tests/tools.rs` for `cases.rs`. Every other text is
/// returned as it is. Each declared root is an absolute path, as the script writes it, so a
/// declaration resolves alike wherever it stands. The script's other generated lines, a constant
/// assertion, the `tools!` call and the constant `CASES`, declare no module and are left out.
///
/// # Errors
///
/// `spliced` returns the error of [`list`] for the directory an include stands for, an error of
/// the working directory's lookup for a relative `path`, and an `InvalidData` error for a root
/// that a string literal would escape.
pub(crate) fn spliced(text: String, path: &Path) -> Result<String, PathError> {
    if !text.contains("OUT_DIR") {
        return Ok(text);
    }
    let includer = GENERATED
        .iter()
        .find_map(|generated| Some((generated, generated.package(path)?)));
    let Some((generated, package)) = includer else {
        return Ok(text);
    };
    let masked = code(&text);
    let mut spliced = String::new();
    let mut kept = 0;
    for found in INCLUDE.captures_iter(&text) {
        let whole = found.get_match();
        let in_code = masked[whole.range()].trim_start().starts_with("include!")
            && masked.as_bytes()[whole.end() - 1] == b';';
        if !in_code || generated.file != &found[1] {
            continue;
        }
        spliced.push_str(&text[kept..whole.start()]);
        // The include's own line feed ends the last declaration.
        spliced.push_str(generated.declarations(&package)?.trim_end_matches('\n'));
        kept = whole.end();
    }
    spliced.push_str(&text[kept..]);
    Ok(spliced)
}

#[cfg(test)]
#[path = "generated_tests.rs"]
mod tests;
