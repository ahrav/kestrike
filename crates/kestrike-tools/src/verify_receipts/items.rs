//! The `fn` and `mod` items of one masked code, its blocks, and the items a scope declares
//! directly. Masking blanks comments and literal contents, so every brace and every keyword these
//! patterns meet is code. Each byte offset in the masked code identifies the same position in its
//! source.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, compiled};
use crate::control_text::{listed_name, name_of, nested, outermost};
use crate::production_text::closing;
use crate::text::is_space;

/// One attribute, whose bracket nests brackets two deep.
pub(super) const ATTRIBUTE: &str = r"#\[(?:[^\[\]]|\[(?:[^\[\]]|\[[^\[\]]*\])*\])*\]";

/// `NAME_CHARACTER` matches ASCII letters, digits, `_`, and characters outside ASCII other than
/// white space, U+200E and U+200F.
pub(super) const NAME_CHARACTER: &str =
    r"[^\x00-\x2f\x3a-\x40\x5b-\x5e\x60\x7b-\x7f\s\x{200e}\x{200f}]";

/// Group 1 holds the attribute lines, among which blank lines may stand; group 2 or 3 the
/// keyword, group 4 the name as written, and group 5 the `;` or `{` behind it, or the empty text.
static ITEM: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?m)^((?:[ \t]*(?:{ATTRIBUTE}[ \t]*)*\n)*(?:[ \t]*(?:{ATTRIBUTE}[ \t]*)+)?)[ \t]*(?:pub(?:\([^)]*\))?{SPACE}+)?(?:(?:async{SPACE}+)?(fn)|(mod)){SPACE}+((?:r#)?{NAME_CHARACTER}+){SPACE}*([;{{]?)"
    ))
});

/// `UNBUILT` recognizes `#[cfg(any())]` and `#[cfg(false)]`, which disable the item in every
/// build.
pub(super) static UNBUILT: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"#\[{SPACE}*cfg{SPACE}*\({SPACE}*(?:any{SPACE}*\({SPACE}*\)|false){SPACE}*\){SPACE}*\]"
    ))
});

/// Whether `lines`, an item's attribute lines in masked code, hold `#[cfg(any())]` or
/// `#[cfg(false)]` as a direct attribute: a match of [`UNBUILT`] outside every delimiter group
/// of the lines. A match inside another attribute's arguments is argument text.
pub(super) fn unbuilt(lines: &str) -> bool {
    let mut found = UNBUILT.find_iter(lines).peekable();
    if found.peek().is_none() {
        return false;
    }
    let groups = nested(lines);
    found.any(|attribute| outermost(&groups, attribute.start()))
}

/// One inner attribute at the start of the text, with the blank ahead of it; group 1 is its
/// bracket.
static INNER_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A{SPACE}*#{SPACE}*!{SPACE}*({})",
        &ATTRIBUTE[1..]
    ))
});

/// `UNBUILT_INNER` matches a whole bracket that reads `[cfg(any())]` or `[cfg(false)]`.
static UNBUILT_INNER: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A\[{SPACE}*cfg{SPACE}*\({SPACE}*(?:any{SPACE}*\({SPACE}*\)|false){SPACE}*\){SPACE}*\]\z"
    ))
});

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Fn,
    Mod,
}

/// The header of one item: its attribute lines, its signature through its name, and the `;` or
/// `{` directly behind the name where one stands.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    kind: Kind,
    span: Range<usize>,
    attributes: Range<usize>,
    name: Range<usize>,
    ending: Range<usize>,
    unbuilt: bool,
}

impl Item {
    pub fn kind(&self) -> Kind {
        self.kind
    }

    pub fn span(&self) -> Range<usize> {
        self.span.clone()
    }

    /// The item's attribute lines and the attributes on its header line. The range starts at
    /// the first byte of the `ITEM` match.
    pub fn attributes(&self) -> Range<usize> {
        self.attributes.clone()
    }

    /// The name as written, a raw identifier with its `r#`.
    pub fn name(&self) -> Range<usize> {
        self.name.clone()
    }

    /// The `;` or `{` that ends the header, or an empty span at the header's end.
    pub fn ending(&self) -> Range<usize> {
        self.ending.clone()
    }

    /// Whether the attribute lines hold `#[cfg(any())]` or `#[cfg(false)]` as a direct
    /// attribute.
    pub fn unbuilt(&self) -> bool {
        self.unbuilt
    }
}

/// The items of one masked code with its blocks and each scope's unbuilt answer, each computed
/// once. Every scope a method takes is a span of that code. The items stand under two indexes:
/// by the name as the source writes it, which the module walk of a source reads, and by the
/// name as libtest lists it, which the lane's listing reads.
pub struct Items {
    masked: String,
    keys: Vec<(Kind, String)>,
    listed: Vec<Vec<Item>>,
    places: HashMap<(Kind, String), usize>,
    /// Each kind and name as libtest lists it, in the order of its first item.
    spellings: Vec<(Kind, String)>,
    /// For each of `spellings`, the place and the position in `listed` of each of its items, in
    /// source order.
    spelled: Vec<Vec<(usize, usize)>>,
    spelling_places: HashMap<(Kind, String), usize>,
    modules: OnceCell<Vec<Range<usize>>>,
    blocks: OnceCell<Vec<Range<usize>>>,
    unbuilt: RefCell<HashMap<Range<usize>, bool>>,
}

impl Items {
    /// Reads each item of `masked` in source order. A name is indexed by its NFC form, in which
    /// rustc compares two names, and a raw identifier keeps its `r#`. The second index holds
    /// each item under the one spelling libtest lists its name by ([`listed_name`]): `r#probe`
    /// under `probe` and `r#type` under `r#type`. An item whose name has no such spelling, a
    /// raw identifier of a word the editions differ on, stands in the first index alone.
    pub fn new(masked: &str) -> Self {
        let mut items = Self {
            masked: masked.to_owned(),
            keys: Vec::new(),
            listed: Vec::new(),
            places: HashMap::new(),
            spellings: Vec::new(),
            spelled: Vec::new(),
            spelling_places: HashMap::new(),
            modules: OnceCell::new(),
            blocks: OnceCell::new(),
            unbuilt: RefCell::new(HashMap::new()),
        };
        for found in ITEM.captures_iter(masked) {
            let group = |index| found.get(index).map(|group| group.range());
            let kind = if found.get(2).is_some() {
                Kind::Fn
            } else {
                Kind::Mod
            };
            let attributes = group(1).expect("the attribute lines always take part");
            let name = group(4).expect("the name always takes part");
            let item = Item {
                kind,
                span: found.get_match().range(),
                unbuilt: unbuilt(&masked[attributes.clone()]),
                attributes,
                ending: group(5).expect("the ending always takes part"),
                name: name.clone(),
            };
            let spelling = listed_name(&masked[name.clone()]);
            let key = (kind, name_of(&masked[name]));
            let place = *items.places.entry(key.clone()).or_insert_with(|| {
                items.keys.push(key);
                items.listed.push(Vec::new());
                items.listed.len() - 1
            });
            items.listed[place].push(item);
            if let Some(spelling) = spelling {
                let key = (kind, spelling);
                let at = *items.spelling_places.entry(key.clone()).or_insert_with(|| {
                    items.spellings.push(key);
                    items.spelled.push(Vec::new());
                    items.spelled.len() - 1
                });
                items.spelled[at].push((place, items.listed[place].len() - 1));
            }
        }
        items
    }

    pub fn masked(&self) -> &str {
        &self.masked
    }

    /// Each kind and name with its items in source order, the names in the order of their first
    /// item.
    pub fn index(&self) -> impl Iterator<Item = (Kind, &str, &[Item])> {
        self.keys
            .iter()
            .zip(&self.listed)
            .map(|((kind, name), items)| (*kind, name.as_str(), items.as_slice()))
    }

    /// The items of `kind` whose name has the NFC form of `name`, in source order.
    pub fn named(&self, kind: Kind, name: &str) -> &[Item] {
        self.places
            .get(&(kind, name_of(name)))
            .map_or(&[], |&place| &self.listed[place])
    }

    /// Each kind and name as libtest lists it with its items in source order, the names in the
    /// order of their first item.
    pub fn listed_index(&self) -> impl Iterator<Item = (Kind, &str, Vec<&Item>)> {
        let spelled = self.spellings.iter().zip(&self.spelled);
        spelled.map(|((kind, name), at)| (*kind, name.as_str(), self.placed(at)))
    }

    /// The items of `kind` that libtest lists as `name`, in source order: the name is compared
    /// as given, so a spelling libtest does not print finds none.
    fn spelled(&self, kind: Kind, name: &str) -> Vec<&Item> {
        let at = self.spelling_places.get(&(kind, name.to_owned()));
        at.map_or_else(Vec::new, |&at| self.placed(&self.spelled[at]))
    }

    fn placed(&self, at: &[(usize, usize)]) -> Vec<&Item> {
        let items = at.iter();
        items
            .map(|&(place, position)| &self.listed[place][position])
            .collect()
    }

    /// The span of each `mod` item that ends in `{`, in the index's order: from the item's start
    /// to the offset past the brace that closes its `{`, or to the code's end for an unmatched
    /// `{`. The result includes nested inline modules.
    pub fn inline_modules(&self) -> &[Range<usize>] {
        self.modules.get_or_init(|| {
            self.index()
                .filter(|(kind, _, _)| *kind == Kind::Mod)
                .flat_map(|(_, _, items)| items)
                .filter(|item| &self.masked[item.ending.clone()] == "{")
                .map(|item| {
                    let closed = closing(&self.masked, item.ending.start);
                    item.span.start..closed.unwrap_or(self.masked.len())
                })
                .collect()
        })
    }

    /// The span of each brace block, sorted: from its opening brace to the offset past the brace
    /// that closes it, or to the code's end for an unmatched `{`. The scan skips each unmatched
    /// `}`.
    pub fn brace_blocks(&self) -> &[Range<usize>] {
        self.blocks.get_or_init(|| {
            let mut blocks = Vec::new();
            let mut opened = Vec::new();
            for (at, byte) in self.masked.bytes().enumerate() {
                match byte {
                    b'{' => opened.push(at),
                    b'}' => blocks.extend(opened.pop().map(|start| start..at + 1)),
                    _ => {}
                }
            }
            blocks.extend(opened.into_iter().map(|start| start..self.masked.len()));
            blocks.sort_by_key(|block| (block.start, block.end));
            blocks
        })
    }

    /// The bracket of each inner attribute that opens `scope`, in order. Reading starts at the
    /// scope's start, after an opening `{`, or after a shebang line when the scope starts at
    /// offset 0. It ends at the first text other than an inner attribute or at the scope's end.
    /// The result is empty for a start past the scope's end and for a scope edge inside a
    /// character.
    pub fn scope_opening(&self, scope: &Range<usize>) -> Vec<Range<usize>> {
        let masked = self.masked.as_str();
        let mut at = scope.start + usize::from(masked.as_bytes().get(scope.start) == Some(&b'{'));
        if at == 0
            && let Some(end) = shebang_end(masked)
        {
            at = end;
        }
        let end = scope.end.min(masked.len());
        let mut brackets = Vec::new();
        // The pattern runs only where a `#` stands behind the blanks: its search costs time in
        // the blank lines that a masked comment leaves at a scope's start.
        while let Some(ahead) = masked.get(at..end) {
            let marked = ahead.trim_start_matches(|c: char| is_space(u32::from(c)));
            if !marked.starts_with('#') {
                break;
            }
            let Some(found) = INNER_ATTRIBUTE.captures(marked) else {
                break;
            };
            at = end - marked.len();
            let bracket = found.get(1).expect("the bracket always takes part");
            brackets.push(at + bracket.start()..at + bracket.end());
            at += found.get_match().end();
        }
        brackets
    }

    /// Whether `scope` opens with `#![cfg(any())]` or `#![cfg(false)]`, alone or among its
    /// other inner attributes. These predicates disable the module in every build.
    pub fn unbuilt_scope(&self, scope: &Range<usize>) -> bool {
        if let Some(&unbuilt) = self.unbuilt.borrow().get(scope) {
            return unbuilt;
        }
        let unbuilt = self
            .scope_opening(scope)
            .into_iter()
            .any(|bracket| UNBUILT_INNER.is_match(&self.masked[bracket]));
        self.unbuilt.borrow_mut().insert(scope.clone(), unbuilt);
        unbuilt
    }

    /// The `kind` items named `name` that `scope` declares directly, in source order: each whose
    /// start lies in the scope and outside every nested block that starts at or after the
    /// scope's start and differs from the scope itself. For `fn` matches, only inline modules
    /// count as nested blocks. For `mod` matches, all brace blocks count. When `unbuilt` is
    /// true, the method returns only items marked `#[cfg(any())]` or `#[cfg(false)]`; when
    /// false, it returns only the remaining items. The method returns an empty vector when
    /// [`Items::unbuilt_scope`] returns `true` for `scope`.
    pub fn direct_matches(
        &self,
        scope: &Range<usize>,
        kind: Kind,
        name: &str,
        unbuilt: bool,
    ) -> Vec<&Item> {
        self.direct(self.named(kind, name).iter(), scope, kind, unbuilt)
    }

    /// [`Items::direct_matches`] over the items that libtest lists as `name`: `probe` finds
    /// `fn r#probe` and `r#probe` finds none, so one declaration answers to one name.
    pub fn listed_matches(
        &self,
        scope: &Range<usize>,
        kind: Kind,
        name: &str,
        unbuilt: bool,
    ) -> Vec<&Item> {
        self.direct(self.spelled(kind, name).into_iter(), scope, kind, unbuilt)
    }

    fn direct<'a>(
        &'a self,
        named: impl Iterator<Item = &'a Item>,
        scope: &Range<usize>,
        kind: Kind,
        unbuilt: bool,
    ) -> Vec<&'a Item> {
        if self.unbuilt_scope(scope) {
            return Vec::new();
        }
        let blocks = match kind {
            Kind::Fn => self.inline_modules(),
            Kind::Mod => self.brace_blocks(),
        };
        named
            .filter(|item| {
                let at = item.span.start;
                scope.contains(&at)
                    && item.unbuilt == unbuilt
                    && !blocks.iter().any(|block| {
                        scope.start <= block.start
                            && block.start < at
                            && at < block.end
                            && block != scope
                    })
            })
            .collect()
    }
}

/// `shebang_end` returns the end of the first line for a leading shebang: the offset of the
/// first line feed, or the code's length. It returns `None` when `#!` precedes optional white
/// space and `[`, which make the line an inner attribute.
fn shebang_end(masked: &str) -> Option<usize> {
    let rest = masked.strip_prefix("#!")?;
    if rest
        .trim_start_matches(|c: char| is_space(u32::from(c)))
        .starts_with('[')
    {
        return None;
    }
    Some(masked.find('\n').unwrap_or(masked.len()))
}
