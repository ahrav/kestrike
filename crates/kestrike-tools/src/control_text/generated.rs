//! The modules that the tools crate's build script declares, as a reader of sources finds them.
//!
//! `crates/kestrike-tools/build.rs` lists `src/tools/` and `tests/` of its package and writes one
//! module declaration for each entry it takes as a module into a file of `OUT_DIR`, `tools.rs`
//! and `cases.rs`, which `src/tools/mod.rs` and `tests/tools.rs` include. No checkout holds those
//! two files, so a walk of the sources reaches no tool's module and no case of the test
//! executable `tools`. [`spliced`] declares the script's modules in the place of each of the two
//! includes, and [`list_within`] restates the script's rule for the entries of one directory, with the
//! script's own three parameters and its refusals, beside the file the list is read for and a
//! ceiling on the list of entry names it keeps.
//!
//! The script and this file state one rule twice, and a maintainer who edits it in one edits it
//! in the other. Three kinds of case hold the two together. One compares the modules of [`list_within`]
//! with the declarations the script wrote for the build under test, which covers the entries the
//! checkout holds. One holds the keyword list and each call's directory, skipped entry and
//! reserved names to the script's text. The planted cases hold each refusal to a sentence written
//! in the case, and no case compares a refusal's reason with the script's text.
//!
//! The script writes each module's root as an absolute path. [`spliced`] writes the same file's
//! path relative to the including file's directory, so the text it gives holds nothing of the
//! place of the checkout.

use std::cell::LazyCell;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{compiled, word_edges};
use crate::ownership::PathError;
use crate::rust_text::code;
use crate::rust_tokens::shebang_end;

use super::declarations::{blank, blanks, nested, outermost};
use super::roots::LIMIT;

/// One module of a listed directory: `id` is the module's name, `root` the path of its source
/// file under the directory as the caller names it, and `relative` the same file's path from the
/// directory, `<id>.rs` for a file entry and `<id>/mod.rs` for a directory entry.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Module {
    pub id: String,
    pub root: String,
    pub relative: String,
}

/// The strict and reserved keywords of edition 2024 that match `[a-z][a-z0-9_]*`, which the build
/// script refuses as module names.
pub(super) const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

fn refused(path: &Path, reason: String) -> PathError {
    PathError::new(path, io::Error::new(io::ErrorKind::InvalidData, reason))
}

pub(super) fn too_large(path: &Path, reason: String) -> PathError {
    PathError::new(path, io::Error::new(io::ErrorKind::FileTooLarge, reason))
}

fn is_module_name(id: &str) -> bool {
    let mut bytes = id.bytes();
    bytes.next().is_some_and(|byte| byte.is_ascii_lowercase())
        && bytes.all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// `list_within` returns the modules the build script declares for `directory`, in ascending order of
/// their entry names' bytes: the script's `list`, with its parameters. `skip` names the one entry
/// left out, the file that includes the declarations, and `taken` the module names that file
/// reserves. An entry whose name starts with `.` is passed over, and so is every entry that is
/// neither a directory, a link to one, nor named `*.rs`. Each other entry is a module: a regular
/// file `<id>.rs`, or a directory `<id>/` that holds a regular file `mod.rs`, where `<id>` matches
/// `[a-z][a-z0-9_]*`. The scratch list of entry names is bound: each name is charged its slot
/// and its bytes ahead of being kept.
///
/// # Errors
///
/// `list_within` returns the listing's or a status lookup's error with its path, and an `InvalidData`
/// error with the entry's path and the script's reason for the first entry, in the order of the
/// names, that the script refuses: a name outside UTF-8, a link, a directory with no regular file
/// `mod.rs`, an entry that is neither a regular file nor a directory, a module name outside the
/// pattern, a keyword or a name of `taken`, and a file beside the directory of the same module.
/// A `directory` whose path is outside UTF-8 is refused the same way, since the script names each
/// root as text. `FileTooLarge` with `at`, the file a caller reads the list for, where the
/// entry names kept for sorting pass `ceiling` bytes.
pub(super) fn list_within(
    directory: &Path,
    skip: &str,
    taken: &[&str],
    at: &Path,
    ceiling: u64,
) -> Result<Vec<Module>, PathError> {
    let Some(prefix) = directory.to_str() else {
        let reason = "the build script names each module's root as UTF-8 text";
        return Err(refused(directory, reason.to_owned()));
    };
    let failed = |error| PathError::new(directory, error);
    let mut names = Vec::new();
    let mut held = 0_u64;
    for entry in fs::read_dir(directory).map_err(failed)? {
        let name = entry.map_err(failed)?.file_name();
        if name != skip {
            let slot = size_of::<OsString>() + name.len();
            held = held.saturating_add(slot as u64);
            if held > ceiling {
                let reason =
                    format!("the entry names of {prefix} hold more than {ceiling} bytes as a list");
                return Err(too_large(at, reason));
            }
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
        let relative = root[prefix.len() + 1..].to_owned();
        modules.push(Module { id, root, relative });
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

/// Whether the masked code `before` ends, blanks aside, with an outer attribute `#[...]`.
/// Bracket balance finds the attribute's `[`, so an attribute may span several lines. The
/// blanks are the lexer's ([`blanks`]): U+200E or U+200F behind the attribute's bracket, or
/// between its `#` and its `[`, cuts it from nothing.
pub(crate) fn attributed(before: &str) -> bool {
    ahead_of_brackets(before).is_some_and(|head| head.ends_with('#'))
}

/// What stands, blanks aside, ahead of the bracket group that ends the masked code `before`:
/// the text ahead of the `[` that its last `]` closes, by bracket balance. `None` where
/// `before` ends with no `]` or its last group never opens.
fn ahead_of_brackets(before: &str) -> Option<&str> {
    let before = before.trim_end_matches(blanks);
    let mut open = 0usize;
    for (at, byte) in before.bytes().enumerate().rev() {
        match byte {
            b']' => open += 1,
            _ if open == 0 => return None,
            b'[' if open == 1 => return Some(before[..at].trim_end_matches(blanks)),
            b'[' => open -= 1,
            _ => {}
        }
    }
    None
}

/// Whether an item may start behind the masked code `before`: blanks and the inner
/// attributes of the scope aside, `before` is empty or ends with the `;` or the `}` that
/// ends an item or with the `{` that opens a scope. Any other token there, a qualifier such
/// as `default` or an outer attribute among them, belongs to the item behind it, which a
/// reader that starts the item at its visibility or its keyword does not read whole.
pub(crate) fn starts_item(before: &str) -> bool {
    let mut before = before.trim_end_matches(blanks);
    while let Some(head) = ahead_of_brackets(before) {
        let inner = head
            .strip_suffix('!')
            .map(|head| head.trim_end_matches(blanks));
        let Some(rest) = inner.and_then(|head| head.strip_suffix('#')) else {
            return false;
        };
        before = rest.trim_end_matches(blanks);
    }
    before.is_empty() || before.ends_with([';', '}', '{'])
}

/// Whether an item may start at offset `at` of `code`, a scope text's masked code:
/// [`starts_item`] for the code ahead of `at`, behind the interpreter line of a text that
/// opens with one, which the compiler discards.
pub(crate) fn item_starts_at(code: &str, at: usize) -> bool {
    starts_item(&code[shebang_end(code).min(at)..at])
}

/// The head of a definition of a macro named `include` in masked code, by `macro_rules!` or
/// by `macro`, and the keyword of an import.
static LOCAL: LazyLock<Regex> = LazyLock::new(|| {
    let blank = blank();
    compiled(&format!(
        r"\bmacro(?:_rules{blank}*!{blank}*|{blank}+)(?:r#)?include\b|\b(use)\b"
    ))
});

/// Whether `code`, a file's masked code, spells a definition of a macro named `include` or
/// an import that binds that name: a `macro_rules!` or a `macro` of the name, at any place
/// of the text, or a `use` declaration that binds the name, as the last segment of a path
/// or behind `as`. In such a file the line `include!(..);` can call that macro, where the
/// reader takes it for the built-in one.
///
/// The answer is of spellings, and no name is resolved. An import of a function or of a
/// module of that name, and a binding at a place the call cannot see, answer as a macro in
/// scope does. A glob import, a `#[macro_use]`, a macro that an enclosing file, a spliced
/// sibling or a macro's expansion defines are not read, and a call written
/// `::core::include!` is no call of the line the readers take.
///
/// A `use` inside an import already read is passed over, so the text is read once; a
/// definition is asked wherever it stands.
pub(super) fn binds_include(code: &str) -> bool {
    // The end of the last import read.
    let mut read = 0;
    LOCAL.captures_iter(code).any(|found| {
        let Some(import) = found.get(1) else {
            return true;
        };
        if import.start() < read {
            return false;
        }
        let declared = &code[import.end()..];
        let declared = &declared[..declared.find(';').unwrap_or(declared.len())];
        read = import.end() + declared.len();
        declared.match_indices("include").any(|(at, name)| {
            let behind = declared[at + name.len()..].trim_start_matches(blanks);
            word_edges(declared, at, at + name.len())
                && (behind.is_empty() || behind.starts_with([',', '}']))
        })
    })
}

impl Generated {
    /// The package directory of `path` where `path` is this file's includer in a tools package.
    fn package<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        let above = Path::new(self.includer).components().count();
        let package = path
            .ends_with(self.includer)
            .then(|| path.ancestors().nth(above))
            .flatten()?;
        package.ends_with(PACKAGE).then_some(package)
    }

    /// Whether the build supplies this file's list to the including file at `path` of
    /// `package`, whose masked code is `code`: asked ahead of the list. A `strict` read
    /// asks for a regular file `build.rs` at the package's top, the default place of a
    /// build script. It reads neither the manifest's `build` key nor a line of the script.
    ///
    /// # Errors
    ///
    /// `InvalidData` with `path` for a file that [`binds_include`], whose include can be
    /// another macro's call, and, for a `strict` read, for a package with no regular file
    /// `build.rs` at its top. A status lookup of the
    /// script that fails otherwise than for an absent entry is returned with the script's
    /// path.
    fn supplied(
        &self,
        package: &Path,
        path: &Path,
        code: &str,
        strict: bool,
    ) -> Result<(), PathError> {
        if binds_include(code) {
            let reason = "the file's text spells a definition or an import of a macro named \
                          `include`, so its include of a generated module list can be that \
                          macro's call, and the reader takes the list from the built-in \
                          macro alone";
            return Err(refused(path, reason.to_owned()));
        }
        if !strict {
            return Ok(());
        }
        let script = package.join("build.rs");
        let regular = match fs::symlink_metadata(&script) {
            Ok(entry) => entry.is_file(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(PathError::new(&script, error)),
        };
        if !regular {
            let reason = format!(
                "the file includes the module list {}, which a build script writes, and its \
                 package holds no regular build script at {}",
                self.file,
                script.display()
            );
            return Err(refused(path, reason));
        }
        Ok(())
    }

    /// The declarations this file's include stands for in `package`: for each module of the
    /// listed directory, a `#[path]` line that names the module's root from that directory, where
    /// the including file stands, and a `mod` line. A root is a module's name with `.rs` or
    /// `/mod.rs` behind it, so its text is its own string literal. The text is charged against
    /// `ceiling` bytes as each module's lines are written, and the list of entry names against
    /// the same ceiling.
    ///
    /// # Errors
    ///
    /// The errors of [`list_within`], and `FileTooLarge` with `at`, the including file, for a list of
    /// entry names or a text of declarations that passes `ceiling` bytes.
    fn declarations(&self, package: &Path, at: &Path, ceiling: u64) -> Result<String, PathError> {
        let visibility = if self.public { "pub " } else { "" };
        let mut text = String::new();
        let directory = package.join(self.directory);
        for module in list_within(&directory, self.skip, self.taken, at, ceiling)? {
            text.push_str(&format!(
                "#[path = \"{}\"]\n{visibility}mod {};\n",
                module.relative, module.id
            ));
            if text.len() as u64 > ceiling {
                let reason = format!(
                    "the declarations of {} hold more than {ceiling} bytes",
                    self.directory
                );
                return Err(too_large(at, reason));
            }
        }
        Ok(text)
    }
}

/// `spliced` returns `text`, the source of the file at `path`, with each include of a file the
/// tools crate's build script generates replaced by a declaration of each module the script
/// writes there. An include counts where it stands in code at a line's start, outside every
/// delimiter group of [`nested`] and where an item may start ([`item_starts_at`]), in the one
/// file of a tools package, `crates/kestrike-tools`
/// under any top, that includes that generated file: `src/tools/mod.rs` for `tools.rs` and
/// `tests/tools.rs` for `cases.rs`. `spliced` preserves all other text, including includes
/// inside braces, parentheses, or brackets and an include behind a path qualifier that ends
/// on the line above, which is another macro's call. Readers discover generated modules only
/// through matching top-level includes. The script writes each module's root as an absolute
/// path; `spliced` names the same file from the including file's directory, where Rust resolves
/// a `#[path]` of a module declared at the top level of a `mod.rs` or of a crate's root. The
/// script's other generated lines, a constant assertion, the `tools!` call and the constant
/// `CASES`, declare no module and are left out. The directory is listed and its declarations
/// are written once for a file, whatever the count of its includes, and the whole text with the
/// declarations in place of each include stays within [`LIMIT`] bytes, the bound of a root with
/// its sibling includes.
///
/// # Errors
///
/// `spliced` returns the error of [`list_within`] for the directory an include stands for.
/// `FileTooLarge` with `path` where the list of the directory's entry names, the declarations,
/// or the file's text with the declarations in place of its includes passes [`LIMIT`] bytes;
/// the text is charged ahead of each include's declarations being appended.
/// `spliced` returns `InvalidData` with `path` when an outer attribute immediately precedes an
/// include of a generated list. A `cfg` or `cfg_attr` on the macro call gates the whole list,
/// and Rust ignores any other attribute on a macro call.
/// In the declarations, the attribute would apply only to the first module, so `spliced`
/// refuses every outer attribute. `spliced` returns `InvalidData` with `path`, ahead of the
/// listing, for a file whose include counts and whose own text spells a definition or an
/// import of a macro named `include` ([`binds_include`]): the line can call that macro, and
/// the list is the built-in macro's alone.
pub(crate) fn spliced(text: String, path: &Path) -> Result<String, PathError> {
    spliced_with(text, path, false, nested)
}

/// [`spliced`] for a strict read, which takes a generated list from a package that can write
/// it alone: the script's presence is asked ahead of the list.
///
/// # Errors
///
/// The errors of [`spliced`], and `InvalidData` with `path` where the file's include counts
/// and its package holds no regular file `build.rs` at its top. No line of the script is
/// read.
pub(crate) fn strictly_spliced(text: String, path: &Path) -> Result<String, PathError> {
    spliced_with(text, path, true, nested)
}

/// `spliced_with` calls `groups` on the masked code at most once, when the first include stands
/// in code and names the file's own list. `spliced_with` reuses those ranges to test whether
/// each matching include is outermost. With `strict`, the read is [`strictly_spliced`]'s.
fn spliced_with(
    text: String,
    path: &Path,
    strict: bool,
    groups: impl FnOnce(&str) -> Vec<Range<usize>>,
) -> Result<String, PathError> {
    let includer = GENERATED
        .iter()
        .find_map(|generated| Some((generated, generated.package(path)?)));
    let Some((generated, package)) = includer else {
        return Ok(text);
    };
    if !text.contains("OUT_DIR") {
        return Ok(text);
    }
    let masked = code(&text);
    let groups = LazyCell::new(|| groups(&masked));
    let mut spliced = String::new();
    let mut kept = 0;
    let mut declared: Option<String> = None;
    let mut bytes = text.len() as u64;
    for found in INCLUDE.captures_iter(&text) {
        let whole = found.get_match();
        let in_code = masked[whole.range()].trim_start().starts_with("include!")
            && masked.as_bytes()[whole.end() - 1] == b';';
        if !in_code || generated.file != &found[1] || !outermost(&groups, whole.start()) {
            continue;
        }
        if attributed(&masked[..whole.start()]) {
            let reason = "an outer attribute on the include of a generated module list: a cfg \
                          or cfg_attr gates the whole expansion and Rust ignores any other \
                          attribute on a macro call, and the reader can restate neither";
            return Err(refused(path, reason.to_owned()));
        }
        // An include at which no item may start is another macro's call, as behind a path
        // qualifier that ends on the line above: it stays as written and lists no module.
        if !item_starts_at(&masked, whole.start()) {
            continue;
        }
        let declarations = match &declared {
            Some(declarations) => declarations,
            None => {
                generated.supplied(package, path, &masked, strict)?;
                let mut written = generated.declarations(package, path, LIMIT)?;
                // The include's own line feed ends the last declaration.
                written.truncate(written.trim_end_matches('\n').len());
                declared.insert(written)
            }
        };
        bytes = bytes
            .saturating_sub(whole.len() as u64)
            .saturating_add(declarations.len() as u64);
        if bytes > LIMIT {
            let reason =
                format!("the file holds more than {LIMIT} bytes with its generated declarations");
            return Err(too_large(path, reason));
        }
        spliced.push_str(&text[kept..whole.start()]);
        spliced.push_str(declarations);
        kept = whole.end();
    }
    spliced.push_str(&text[kept..]);
    Ok(spliced)
}

#[cfg(test)]
#[path = "generated_tests.rs"]
mod tests;
