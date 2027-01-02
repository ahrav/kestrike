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
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use unicode_ident::is_xid_continue;

use crate::classes::compiled;
use crate::ownership::PathError;
use crate::rust_text::code;

use super::declarations::{blank, blanks, nested, outermost};
use super::roots::{ALIASING, LIMIT};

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

/// One file the build script generates: `includer` is the file of the package that includes it by
/// the statement `call`, `directory` the directory the script lists for it, with `skip` and
/// `taken` as it passes them to its `list`, `public` whether it declares each module `pub`,
/// and `bare` the macros that `call` names with no path.
struct Generated {
    call: &'static str,
    includer: &'static str,
    directory: &'static str,
    skip: &'static str,
    taken: &'static [&'static str],
    public: bool,
    bare: &'static [&'static str],
}

/// The tools package's directory below a checkout's top, which the build script holds as `PLACE`.
const PACKAGE: &str = "crates/kestrike-tools";

/// The two generated files. `tests/tools.rs` is a root, where a macro that any case module exports
/// takes a bare `include!`, `concat!` or `env!`, so its call is read by the standard library's
/// paths alone. The names of the call in `src/tools/mod.rs` are bare, and the compiler gives a
/// bare name to the file's own macro of that name ahead of the standard library's. The reader
/// takes them for the standard library's where the file's own code holds none of them at
/// another place than a call of the list, neither `macro_use` nor `macro_escape`
/// ([`rebound`]), and no glob in a `use` of its own scope ([`glob`]). A macro that a text
/// above the file gives
/// the name, by a definition ahead of the module's declaration or by `macro_use` there, is not
/// read: the seal cases of `tests/measure/above.rs` hold the committed tree to none.
const GENERATED: [Generated; 2] = [
    Generated {
        call: r#"include!(concat!(env!("OUT_DIR"), "/tools.rs"));"#,
        includer: "src/tools/mod.rs",
        directory: "src/tools",
        skip: "mod.rs",
        taken: &["std", "tests"],
        public: true,
        bare: &["include", "concat", "env"],
    },
    Generated {
        call: r#"::core::include!(::core::concat!(::core::env!("OUT_DIR"), "/cases.rs"));"#,
        includer: "tests/tools.rs",
        directory: "tests",
        skip: "tools.rs",
        taken: &["std", "tools"],
        public: false,
        bare: &[],
    },
];

/// The attributes that bring the macros of another file into a file's textual scope.
const IMPORTS: [&str; 2] = ["macro_use", "macro_escape"];

#[cfg(test)]
thread_local! {
    /// How often [`rebound`] has held a place of a name against a call's span on this
    /// thread, a step of its cursor past a span among them.
    pub(super) static PROBED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The first identifier of `code`, a file's masked code, by which the file's own text can
/// give a macro of `bare`, the names its list's call writes with no path, to another macro
/// than the standard library's: one of those names at another place than `calls`, the spans
/// of the calls of the list that the splice takes, in the order of the code, or a word of
/// [`IMPORTS`] at any place. The answer is the word with its offset.
///
/// The read is of tokens and resolves no name. A raw identifier is the identifier of its
/// word. A word in a comment or in a literal is blank in the code, and a lifetime and a part
/// of a longer identifier are no identifier of the word. So a use of the name for another
/// purpose, as `std::env::var`, answers as a definition or an import of a macro does, and
/// so does the text of the list's call where the splice takes no call: in a macro's input,
/// in a block or behind other code on its line, the names it writes can be any macro's.
fn rebound(
    code: &str,
    bare: &[&'static str],
    calls: &[Range<usize>],
) -> Option<(&'static str, usize)> {
    let identifier = |at: usize, word: &str| {
        let head = &code[..at];
        let head = head.strip_suffix("r#").unwrap_or(head);
        !head.ends_with(is_xid_continue)
            && !head.ends_with('\'')
            && !code[at + word.len()..].starts_with(is_xid_continue)
    };
    let names = bare.iter().map(|word| (*word, true));
    let words = names.chain(IMPORTS.iter().map(|word| (*word, false)));
    let first = words.filter_map(|(word, name)| {
        // The places of one word ascend, as the spans do, so one cursor steps through the
        // spans for every place of the word: a span that ends at or ahead of a place ends
        // ahead of each later place.
        let mut next = 0;
        let mut called = |at: usize| {
            while calls.get(next).is_some_and(|call| call.end <= at) {
                #[cfg(test)]
                PROBED.with(|probed| probed.set(probed.get() + 1));
                next += 1;
            }
            #[cfg(test)]
            PROBED.with(|probed| probed.set(probed.get() + 1));
            calls.get(next).is_some_and(|call| call.contains(&at))
        };
        let mut places = code.match_indices(word).map(|(at, _)| at);
        let at = places.find(|&at| identifier(at, word) && !(name && called(at)))?;
        Some((word, at))
    });
    first.min_by_key(|&(_, at)| at)
}

/// The offset of the first glob of a `use` declaration at the outer depth of `code`, a
/// file's masked code whose outermost delimiter groups are `groups`: the first `*` between
/// the keyword `use` there and the `;` that ends its declaration. Such a glob can bring a
/// macro of any name into the file's own scope with no spelling of the name in the file.
/// A `use` inside a group binds nothing at the file's scope: the body of an inline module
/// or of a function, a macro's input. A `use` with `<` behind it is the bound of an opaque
/// type and no import, and a raw `r#use` is an identifier.
fn glob(code: &str, groups: &[Range<usize>]) -> Option<usize> {
    let mut from = 0;
    while let Some(found) = code[from..].find("use") {
        let at = from + found;
        from = at + "use".len();
        let head = &code[..at];
        let keyword = !head.ends_with(is_xid_continue)
            && !head.ends_with(['#', '\''])
            && !code[from..].starts_with(is_xid_continue);
        let tree = &code[from..];
        if !keyword || !outermost(groups, at) || tree.trim_start_matches(blanks).starts_with('<') {
            continue;
        }
        let end = tree.find(';').unwrap_or(tree.len());
        if let Some(star) = tree[..end].find('*') {
            return Some(from + star);
        }
        from += end;
    }
    None
}

/// Whether the masked code `before` ends, blanks aside, with an outer attribute `#[...]`.
/// Bracket balance finds the attribute's `[`, so an attribute may span several lines. The
/// blanks are the lexer's ([`blanks`]): U+200E or U+200F behind the attribute's bracket, or
/// between its `#` and its `[`, cuts it from nothing.
pub(crate) fn attributed(before: &str) -> bool {
    ahead_of_brackets(before).is_some_and(|head| head.ends_with('#'))
}

/// An `include!` in each spelling of the standard library's paths, with the lexer's blanks
/// between its tokens: U+200E or U+200F ahead of the `!` or inside the path parts no call.
/// A raw identifier is the identifier of its word, so the name and the crate of the path
/// each stand with or without `r#`, and the match starts at the call's first token: a
/// match from the word `include` would leave `r#` ahead of it, where no item starts.
static INCLUDED: LazyLock<regex::Regex> = LazyLock::new(|| {
    let gap = blank();
    compiled(&format!(
        r"(?:(?:::{gap}*)?(?:\br#)?(?:core|std){gap}*::{gap}*|::{gap}*)?(?:\br#|\b)include{gap}*!"
    ))
});

/// Whether a scope's masked `code` holds an `include!` where an item may start, at its outer depth.
/// Where a splice has read the scope, that is a call it left as written. The file can hold an item
/// that no reader sees.
pub(super) fn includes_item(code: &str) -> bool {
    let groups = LazyCell::new(|| nested(code));
    INCLUDED.find_iter(code).any(|call| {
        let ahead = &code[..call.start()];
        outermost(&groups, call.start()) && (attributed(ahead) || starts_item(ahead))
    })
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

impl Generated {
    /// The directory that holds this file's includer at `path`, as the path writes it:
    /// the package's, where the path's last names are the includer's.
    fn holder<'a>(&self, path: &'a Path) -> Option<&'a Path> {
        let above = Path::new(self.includer).components().count();
        path.ends_with(self.includer)
            .then(|| path.ancestors().nth(above))
            .flatten()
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

    /// Whether the macros that this file's call names with no path are the standard
    /// library's as far as the text of the including file at `path` says, `text` with its
    /// masked code `masked`: asked ahead of the list, by [`rebound`] and [`glob`]. `calls`
    /// are the spans of the calls of the list that the splice takes, and `groups` the
    /// code's outermost delimiter groups.
    ///
    /// # Errors
    ///
    /// `InvalidData` with `path` and the line of the first of these in the file's code: a
    /// name of [`Self::bare`] at another place than a call of `calls`, a word of
    /// [`IMPORTS`], or a glob in a `use` of the file's own scope.
    fn standard(
        &self,
        text: &str,
        masked: &str,
        calls: &[Range<usize>],
        groups: &[Range<usize>],
        path: &Path,
    ) -> Result<(), PathError> {
        if self.bare.is_empty() {
            return Ok(());
        }
        let named = rebound(masked, self.bare, calls).map(|(word, at)| {
            let what = format!("the identifier `{word}` stands in the file's code");
            (at, what)
        });
        let globbed = glob(masked, groups).map(|at| {
            let what = "a glob import stands at the file's own scope".to_owned();
            (at, what)
        });
        let first = named.into_iter().chain(globbed).min_by_key(|(at, _)| *at);
        let Some((at, what)) = first else {
            return Ok(());
        };
        let reason = format!(
            "line {}: {what} beside its include of the module list of {}, whose call names \
             the macros `{}` with no path: the file can give such a name to another macro, \
             and the reader cannot tell a rebound name from a use of the standard library's",
            1 + text[..at].matches('\n').count(),
            self.directory,
            self.bare.join("`, `")
        );
        Err(refused(path, reason))
    }

    /// Whether a regular file `build.rs` stands at the script's default place, the top of
    /// `package`, for the including file at `path`: asked ahead of the list. The read asks
    /// for that file alone. It reads neither the manifest's `build` key nor a line of the
    /// script.
    ///
    /// # Errors
    ///
    /// `InvalidData` with `path` for a package with no regular file `build.rs` at its top. A
    /// status lookup of the script that fails otherwise than for an absent entry is returned
    /// with the script's path.
    fn supplied(&self, package: &Path, path: &Path) -> Result<(), PathError> {
        let script = package.join("build.rs");
        let regular = match fs::symlink_metadata(&script) {
            Ok(entry) => entry.is_file(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(PathError::new(&script, error)),
        };
        if regular {
            return Ok(());
        }
        let reason = format!(
            "the file includes the module list of {}, which a build script writes, and its \
             package holds no regular build script at {}",
            self.directory,
            script.display()
        );
        Err(refused(path, reason))
    }
}

/// An including file of a tools package, by its place: the list it includes, the directory
/// of its package, and whether the file's path writes that place.
struct Includer {
    generated: &'static Generated,
    package: PathBuf,
    /// Whether the path itself ends in the includer's name below a directory named as a
    /// tools package. Where it does not, the system resolves the path to such a place:
    /// through `..`, or through a link on the way to the file's directory.
    written: bool,
}

impl Includer {
    /// The including file at `path`, where the path names one: as the path writes it, or
    /// else as the system resolves the file's directory. A directory that does not resolve
    /// holds no file that a reader has opened, and gives none.
    fn at(path: &Path) -> Option<Self> {
        let placed = |path: &Path| {
            GENERATED.iter().find_map(|generated| {
                let package = generated.holder(path)?;
                package
                    .ends_with(PACKAGE)
                    .then(|| (generated, package.to_owned()))
            })
        };
        if let Some((generated, package)) = placed(path) {
            return Some(Self {
                generated,
                package,
                written: true,
            });
        }
        let resolved = fs::canonicalize(path.parent()?)
            .ok()?
            .join(path.file_name()?);
        let (generated, package) = placed(&resolved)?;
        Some(Self {
            generated,
            package,
            written: false,
        })
    }
}

/// Whether `one` and `other` name one directory, as the system resolves each: the same
/// path, or two paths to one entry of one file system. A path with `..` in it, and one
/// through a link, names the directory it leads to.
///
/// # Errors
///
/// The system's error for a status that fails.
fn same_directory(one: &Path, other: &Path) -> io::Result<bool> {
    if one == other {
        return Ok(true);
    }
    let (one, other) = (fs::metadata(one)?, fs::metadata(other)?);
    Ok(one.dev() == other.dev() && one.ino() == other.ino())
}

/// `spliced` returns `text`, the source of the file at `path`, with each include of a file the
/// tools crate's build script generates replaced by a declaration of each module the script
/// writes there. An include counts where it stands in code at a line's start, is the file's
/// `call` in [`GENERATED`], and stands outside every
/// delimiter group of [`nested`], in the one file of a tools package, `crates/kestrike-tools`
/// under any top, that includes that generated file: `src/tools/mod.rs` for `tools.rs` and
/// `tests/tools.rs` for `cases.rs`. `spliced` preserves all other text, including includes
/// inside braces, parentheses, or brackets. Readers discover generated modules only through
/// matching top-level includes. The script writes each module's root as an absolute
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
/// refuses every outer attribute. It refuses the file the same way where the include's path
/// opens with `::core` and the file gives that name to another crate ([`ALIASING`]), and,
/// ahead of the listing, where the file's code holds a macro name that its call writes with
/// no path at another place than a call the splice takes, or `macro_use` or `macro_escape`
/// ([`rebound`]), or a glob in a `use` of the file's own scope ([`glob`]), and where the
/// reader finds no regular file `build.rs` at the script's default place, the top of the
/// file's package.
///
/// The file is read as its own package compiles it: a root, or a module file that its
/// package's own root reaches. [`spliced_for`] reads a module file for the package of the
/// root that a walk starts from.
pub(crate) fn spliced(text: String, path: &Path) -> Result<String, PathError> {
    spliced_with(text, path, Build::Own, nested)
}

/// The build that a file with an include of a generated list is read for.
pub(super) enum Build<'p> {
    /// The build of the file's own package: the file is read as a root, or by a caller
    /// that walks to it from none.
    Own,
    /// The build of the package at this directory, whose root a walk starts from and which
    /// holds the file as a module, with the walk's answer on the file's own gate: whether
    /// the inner attributes at the head of the file's text, which it is handed, take the
    /// file out of that build. The question is asked where a check of this build would
    /// refuse the file, and at no other time: a walk's gate hears of no file that the
    /// checks pass.
    Of(&'p Path, &'p mut dyn FnMut(&str) -> Result<bool, PathError>),
}

/// [`spliced`] for a module file at `path` that a walk reads for the build of `package`,
/// the directory of the package that holds the walk's root. The list that the include
/// stands for is the one that the compiled package's build script writes.
///
/// # Errors
///
/// The errors of [`spliced`], and `InvalidData` with `path`, ahead of the listing, for an
/// including file of a tools package that is not `package`: a root of another package
/// reaches it, as by a `path` attribute, and compiles it against its own script's output,
/// which the reader does not restate. The two packages are compared as directories, as the
/// system resolves them ([`same_directory`]), and the refusal names the path as written:
/// a path of another package's root that climbs to the tools package is refused, and a
/// path of the tools package's own root that climbs out and back is read. `InvalidData`
/// with `path` as well for a list whose call names `::core`, as the call of
/// `tests/tools.rs` does: the crate's root alone can give that name to another crate, and
/// the file's own text answers for it where the file is the root. Below another root, of
/// its own package too, the file is a module, and the root that compiles it can write
/// `extern crate self as core;` beside a macro named `include`.
///
/// Those two refusals and the one of [`Generated::standard`] hold the file's own text to
/// the build that compiles it. Where one of them would refuse the file, `left_out` is asked
/// whether the file's own inner gate takes it out of the walk's build, and a file that is
/// left out meets none of the three. Every other refusal of the splice stands for it. The
/// errors of `left_out` are returned.
pub(super) fn spliced_for(
    text: String,
    path: &Path,
    package: &Path,
    left_out: &mut dyn FnMut(&str) -> Result<bool, PathError>,
) -> Result<String, PathError> {
    spliced_with(text, path, Build::Of(package, left_out), nested)
}

/// `spliced_with` calls `groups` on the masked code at most once, when the first include stands
/// in code and names the file's own list. `spliced_with` reuses those ranges to test whether
/// each matching include is outermost. `build` is the build the file is read for.
fn spliced_with(
    text: String,
    path: &Path,
    build: Build<'_>,
    groups: impl FnOnce(&str) -> Vec<Range<usize>>,
) -> Result<String, PathError> {
    if !text.contains("OUT_DIR") {
        return Ok(text);
    }
    let Some(includer) = Includer::at(path) else {
        return Ok(text);
    };
    let (generated, package) = (includer.generated, &*includer.package);
    let masked = code(&text);
    let groups = LazyCell::new(|| groups(&masked));
    let aliased = LazyCell::new(|| ALIASING.is_match(&masked));
    let macros = &generated.call[..=generated.call.find('(').expect("a call opens")];
    // Each call of the list that the file holds as an item of its own scope, from its
    // line's start, with whether an outer attribute stands on it. Every other occurrence
    // of the call's text is no call of the list: in a macro's input, in a block or in the
    // place of an expression it gives the file no module.
    let mut calls = Vec::new();
    let mut gates = Vec::new();
    for (at, call) in text.match_indices(generated.call) {
        let line = text[..at].rfind('\n').map_or(0, |feed| feed + 1);
        let whole = line..at + call.len();
        let in_code = masked[at..].starts_with(macros)
            && masked.as_bytes()[whole.end - 1] == b';'
            && text[line..at].trim_start_matches([' ', '\t']).is_empty();
        if !in_code || !outermost(&groups, whole.start) {
            continue;
        }
        let ahead = &masked[..whole.start];
        let gated = attributed(ahead);
        if gated || starts_item(ahead) {
            calls.push(whole);
            gates.push(gated);
        }
    }
    let (compiled, mut left_out) = match build {
        Build::Own => (None, None),
        Build::Of(package, asked) => (Some(package), Some(asked)),
    };
    // The first refusal of the checks that hold the file's own text to the build that
    // compiles it. Which package that is, is asked of the two directories and of no
    // spelling. With `listed`, for a call that the splice takes: the crate's root alone
    // can give `core` to another crate, and a file that a walk reads as a module is no
    // root, so its own text says nothing of the root that compiles it; and the names of
    // the call are the standard library's as far as the file's text says.
    let unheld = |listed: bool| -> Result<Option<PathError>, PathError> {
        if let Some(other) = compiled {
            let same =
                same_directory(other, package).map_err(|error| PathError::new(path, error))?;
            if !same {
                let reason = format!(
                    "the file includes the module list of {}, which the build script of its \
                     own package writes, and the lookup reads it for the build of another \
                     package, at {}, whose script writes the list that build includes",
                    generated.directory,
                    other.display()
                );
                return Ok(Some(refused(path, reason)));
            }
            if listed && generated.call.starts_with("::core") {
                let reason = format!(
                    "the file includes the module list of {} by a call of `::core`, which \
                     its own text holds to the standard library's where the file is its \
                     target's root, and the lookup reads it as a module of another root, \
                     which can give the name `core` to another crate",
                    generated.directory
                );
                return Ok(Some(refused(path, reason)));
            }
        }
        if !listed {
            return Ok(None);
        }
        let named = generated.standard(&text, &masked, &calls, &groups, path);
        Ok(named.err())
    };
    // A file that its own gate takes out of the walk's build meets none of those checks:
    // the gate is asked here, where one of them would refuse the file, and not before.
    let mut held = |refusal: Option<PathError>| -> Result<(), PathError> {
        let Some(refusal) = refusal else {
            return Ok(());
        };
        let out = match &mut left_out {
            Some(asked) => asked(&text)?,
            None => false,
        };
        match out {
            true => Ok(()),
            false => Err(refusal),
        }
    };
    if !includer.written {
        // The path does not write the file's place in its package, so the file stays as
        // written, as it did before the packages were compared as directories. A call of
        // the list in it is refused for the root of another package all the same.
        if !calls.is_empty() {
            held(unheld(false)?)?;
        }
        return Ok(text);
    }
    let mut spliced = String::new();
    let mut kept = 0;
    let mut declared: Option<String> = None;
    let mut bytes = text.len() as u64;
    for (whole, gated) in calls.iter().zip(gates) {
        if generated.call.starts_with("::core") && *aliased {
            let reason = "the file gives the name `core` to another crate, and includes a generated \
                          module list by a macro of that name";
            return Err(refused(path, reason.to_owned()));
        }
        if gated {
            let reason = "an outer attribute on the include of a generated module list: a cfg \
                          or cfg_attr gates the whole expansion and Rust ignores any other \
                          attribute on a macro call, and the reader can restate neither";
            return Err(refused(path, reason.to_owned()));
        }
        let declarations = match &declared {
            Some(declarations) => declarations,
            None => {
                held(unheld(true)?)?;
                generated.supplied(package, path)?;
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
        spliced.push_str(&text[kept..whole.start]);
        spliced.push_str(declarations);
        kept = whole.end;
    }
    spliced.push_str(&text[kept..]);
    Ok(spliced)
}

#[cfg(test)]
#[path = "generated_tests.rs"]
mod tests;
