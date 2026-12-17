//! The rule-catalog scan over Rust syntax trees: `index` records each
//! source file's rule events, `modules` labels each file with its module,
//! and `resolve` attributes rules across files.
//!
//! The rule scan keeps each recorded event's source location for diagnostics.

mod config;
mod index;
mod modules;
mod resolve;

pub(super) use resolve::{Corpus, Report};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, atomic::AtomicBool};

use proc_macro2::Span;

const MACRO_CONSTANT: &str = "a macro's input declares the rule constant";

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    line: usize,
    column: usize,
}

impl From<Span> for Place {
    fn from(span: Span) -> Self {
        let pos = span.start();
        Self {
            line: pos.line,
            column: pos.column.saturating_add(1),
        }
    }
}

impl fmt::Display for Place {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{}:{}", self.line, self.column)
    }
}

/// An event's source place, the index of its owner in `File::owners`, and its inline modules.
struct Site {
    place: Place,
    owner: usize,
    inline: String,
}

/// The rule an expression supplies, as its own file shows it.
enum Value {
    /// The value of a cooked string literal.
    Text(String),
    /// Each string represents one segment of the constant path.
    Constant(Vec<String>),
    /// The first index identifies the function and the second its parameter.
    Parameter(usize, usize),
    /// The file leaves the name's rule unresolved.
    Unbound(String, Option<usize>),
    /// The value of each branch of an `if` or a `match`.
    Branches(Arc<[Self]>),
    /// The rule a local binding holds, with the record of a later write to it.
    Binding(Arc<Bound>),
    /// The expression transfers control instead of supplying a rule value.
    Diverges,
    /// The message describes why the expression's rule value is unknown.
    Unknown(&'static str),
    Declared(String),
}

struct Bound {
    value: Value,
    changed: AtomicBool,
}

/// An entry of `File::functions`, which the first index of `Value::Parameter` names.
struct Function {
    name: String,
    site: Site,
    visible: bool,
    method: bool,
    arity: usize,
    local: bool,
    changed: bool,
    returns: Vec<(Site, Value)>,
}

/// `local` is the callable a local binding names; `shadowed` marks a callee a rule binding hides.
struct Call {
    path: Vec<String>,
    args: Vec<Value>,
    generic: bool,
    method: bool,
    local: Option<usize>,
    shadowed: bool,
    /// What can bind the called name in place of the callable `local`
    /// identifies or the scanned helper of that name.
    undetermined: Option<Hiding>,
}

/// A binding that can shadow a callable's name.
#[derive(Clone, Copy)]
enum Hiding {
    /// A block import, which can bring in a value of the name.
    Import,
    /// A macro pattern, whose expansion decides which of its names it binds.
    MacroPattern,
    /// A block constant, which a `cfg` can remove.
    Gated,
    /// Rebinding the module can change which helper the path identifies.
    Rebound,
}

impl fmt::Display for Hiding {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(match self {
            Self::Import => "a block import",
            Self::MacroPattern => "a macro pattern's binding",
            Self::Gated => "a gated block constant",
            Self::Rebound => "a helper of a rebound module",
        })
    }
}

/// One fact of a source file that rule attribution reads.
enum Event {
    /// A site that raises a rule, with the `Value` its rule resolves from.
    Sink(Value),
    /// A constant declaration; `value` holds its initializer where that is a cooked string literal.
    Const {
        name: String,
        value: Option<String>,
        local: bool,
        string_type: bool,
    },
    /// A call, whose arguments can reach a helper's rule parameter.
    Call(Call),
    /// A multi-segment path, an unbound name, a local callable or a `use` rename; the id names the
    /// local callable where the reference names one.
    Reference(Vec<String>, Option<usize>),
    /// `HistoryName` records the final segment of a path.
    HistoryName(String),
    /// The value of a cooked string literal.
    Text(String),
    /// Unparsed tokens, or a constant header in parsed macro input as a possible declaration.
    Opaque {
        name: String,
        words: BTreeSet<String>,
        /// The constant names the tokens can declare.
        constants: BTreeSet<String>,
        /// Whether the tokens spell a rule sink.
        sink: bool,
        item: bool,
        block: Option<(Place, Place)>,
    },
    /// The scanner records the failure message at the failing span.
    Error(String),
}

/// An entry of `File::owners`, which `Site::owner` indexes; `words` counts each word it owns.
#[derive(Default)]
struct Owner {
    candidate: Option<String>,
    words: BTreeMap<String, usize>,
}

/// Under `owners[0]`, each function, constant or static of inherited visibility opens an owner.
struct File {
    path: String,
    found: Vec<(Site, Event)>,
    owners: Vec<Owner>,
    functions: Vec<Function>,
    modules: Vec<modules::Declaration>,
    guarded: Vec<String>,
}

pub(super) fn read() -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut paths = Vec::new();
    crate::oracle::guard_tests::sources(&root, &root, &mut paths);
    paths.retain(|(path, _)| !path.ends_with("/tests.rs") && !path.contains("/tests/"));
    paths.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
    paths
}
