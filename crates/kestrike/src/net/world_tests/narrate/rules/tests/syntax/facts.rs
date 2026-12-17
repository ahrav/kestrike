//! The rule scan keeps each recorded event's source location for diagnostics.

use super::modules;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, atomic::AtomicBool};

use proc_macro2::Span;

pub(super) const MACRO_CONSTANT: &str = "a macro's input declares the rule constant";

#[derive(Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Place {
    pub(super) line: usize,
    pub(super) column: usize,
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
pub(super) struct Site {
    pub(super) place: Place,
    pub(super) owner: usize,
    pub(super) inline: String,
    pub(super) impl_owner: Option<Vec<String>>,
}

/// `Value` represents an expression's rule before cross-file attribution.
pub(super) enum Value {
    Text(String),
    /// Each string represents one segment of the constant path. The place
    /// records the path's source span.
    Constant(Vec<String>, Place),
    Parameter(usize, usize),
    /// The file leaves the name's rule unresolved.
    Unbound(String, Option<usize>),
    Branches(Arc<[Self]>),
    /// The rule a local binding holds, with the record of a later write to it.
    Binding(Arc<Bound>),
    /// The expression transfers control out of the evaluation path.
    Diverges,
    /// The message describes why the expression's rule value is unknown.
    Unknown(&'static str),
    /// A rule-named constant that a macro of an enclosing block can declare.
    Declared(String),
}

pub(super) struct Bound {
    pub(super) value: Value,
    pub(super) changed: AtomicBool,
}

/// An entry of `File::functions`, which the first index of `Value::Parameter` names.
pub(super) struct Function {
    pub(super) name: String,
    pub(super) site: Site,
    pub(super) visible: bool,
    pub(super) method: bool,
    pub(super) associated: bool,
    pub(super) arity: usize,
    pub(super) min_arity: usize,
    pub(super) local: bool,
    pub(super) definite: bool,
    pub(super) changed: bool,
    pub(super) returns: Vec<(Site, Value)>,
}

/// `local` is the callable a local binding names; `shadowed` marks a callee a rule binding hides.
pub(super) struct Call {
    pub(super) path: Vec<String>,
    pub(super) args: Vec<Value>,
    pub(super) min_arity: usize,
    pub(super) generic: bool,
    pub(super) method: bool,
    pub(super) local: Option<usize>,
    pub(super) shadowed: bool,
    /// What can bind the called name in place of the callable `local`
    /// identifies or the scanned helper of that name.
    pub(super) undetermined: Option<Hiding>,
    /// `receiver` holds the method receiver's type name when known.
    pub(super) receiver: Option<String>,
}

/// A binding that can shadow a callable's name.
#[derive(Clone, Copy)]
pub(super) enum Hiding {
    /// A block import, which can bring in a value of the name.
    Import,
    /// A macro pattern, whose expansion decides which of its names it binds.
    MacroPattern,
    /// A `let` under a `cfg` predicate the scan cannot decide, which binds
    /// the name in some builds alone.
    Conditional,
    /// A block function under such a predicate. No source of the crate
    /// calls one, so a call of its name fails the scan.
    ConditionalItem,
    /// A statement macro of the block, whose expansion can declare or
    /// import a function of the name.
    MacroInput,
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
            Self::Conditional => "a conditional binding",
            Self::ConditionalItem => "a conditional item",
            Self::MacroInput => "a block macro's declaration",
            Self::Gated => "a gated block constant",
            Self::Rebound => "a helper of a rebound module",
        })
    }
}

/// One fact of a source file that rule attribution reads.
pub(super) enum Event {
    /// A site that raises a rule, with the `Value` its rule resolves from.
    Sink(Value),
    /// A constant declaration; `value` holds its initializer where that is a cooked string literal.
    Const {
        name: String,
        value: Option<String>,
        local: bool,
        string_type: bool,
        conditional: bool,
    },
    /// A call, whose arguments can reach a helper's rule parameter.
    Call(Call),
    /// A multi-segment path, an unbound name, a local callable or a `use` rename; the id names the
    /// local callable where the reference names one, and the hiding is `Hiding::Rebound` where a
    /// block binding can change the module that the path's first segment names.
    Reference(Vec<String>, Option<usize>, Option<Hiding>),
    /// A `use` binding: the name it binds, the path it names from the
    /// import's module, a leading empty segment for a rooted path, and the
    /// block it stands in, if any.
    PathImport {
        name: String,
        source: Vec<String>,
        block: Option<(Place, Place)>,
        /// Whether the binding names a module or a type alone, as an alias
        /// of `self`, `crate` or `super` does.
        type_only: bool,
        /// Whether the import stands under a `cfg` predicate the scan
        /// cannot decide.
        conditional: bool,
    },
    /// `HistoryName` records the final segment of a path.
    HistoryName(String),
    /// A name that an `if let` or `while let` pattern binds in function
    /// `function`, with the words of its scrutinee and of the initializers
    /// of the locals the scrutinee names.
    Binder {
        name: String,
        function: Option<usize>,
        words: BTreeSet<String>,
    },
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
        module: bool,
        item: bool,
        block: Option<(Place, Place)>,
        /// Whether the marker's declarations reach past its block, as an
        /// attribute's do. A marker shadows inside its block either way.
        wide: bool,
        /// Whether the tokens form a `macro_rules!` definition's body. A
        /// statement invocation can introduce declarations from that body
        /// into the invocation's block.
        definition: bool,
    },
    /// A statement macro's invocation in a block: the last segment of the
    /// macro's path and the block that holds the invocation.
    Invocation { name: String, block: (Place, Place) },
    /// The scanner records the failure message at the failing span.
    Error(String),
    /// The scan reads the name as the library's macro, or as the library's
    /// method where `method` holds.
    Library { name: String, method: bool },
}

/// An entry of `File::owners`, which `Site::owner` indexes; `words` counts each word it owns.
#[derive(Default)]
pub(super) struct Owner {
    pub(super) candidate: Option<String>,
    pub(super) words: BTreeMap<String, usize>,
}

/// Under `owners[0]`, each function, constant or static of inherited visibility opens an owner.
pub(super) struct File {
    pub(super) path: String,
    pub(super) found: Vec<(Site, Event)>,
    pub(super) owners: Vec<Owner>,
    pub(super) functions: Vec<Function>,
    pub(super) modules: Vec<modules::Declaration>,
    /// The paths, from the source root, that a module-level `include!` of
    /// the file names. A known-false `mod` declaration of such a path
    /// leaves it a root.
    pub(super) includes: Vec<String>,
    /// Each module-level `include!` path, paired with the inline module
    /// path that holds the invocation.
    pub(super) include_modules: Vec<(String, String)>,
    /// The paths of the module-level `include!` items under an undecided
    /// `cfg`.
    pub(super) conditional_includes: BTreeSet<String>,
    /// The module labels a macro of the file can declare, each under the
    /// inline modules that hold the macro: a pathless `mod` of parsed macro
    /// input, and each word of opaque tokens that write `mod`. A known-false
    /// pathless declaration of such a label leaves its file a possible live
    /// route.
    pub(super) possible_modules: BTreeSet<String>,
    /// Each `item_macros` entry maps an inline module path to the path of
    /// one module-level item macro in that module.
    pub(super) item_macros: BTreeMap<String, String>,
    /// The scan treats matching library macro names as potentially
    /// shadowed.
    pub(super) macros: BTreeSet<String>,
    /// The labels of the out-of-line modules a block declares where a macro
    /// of an enclosing block can declare constants: the expansion can
    /// declare constants of each such module.
    pub(super) guarded: Vec<String>,
}
