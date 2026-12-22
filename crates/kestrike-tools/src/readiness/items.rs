//! The checks validate readiness items against their class rows and source grammar, verify that each
//! floor has its required items, and check the structure of the wave plan and authority roles. Each
//! check reads the decoded record and the [`Context`] its caller built, and refuses at the first rule
//! broken. [`check_items`] walks the items in list order, the floors in the order of [`FLOORS`] and
//! the class rows in document order.

use std::collections::{BTreeMap, BTreeSet};

use super::record::listed;
use super::{
    ACTIVATION, AUTHORIZATION, Context, DELEGATE, DOMAINS, FLOOR_ITEMS, FLOORS, GAMEDAY, GATES,
    INVALIDATORS, ITEM_KEYS, JOB_KINDS, KINDS, ROLES, SUBJECT, applicable, distinct_texts, filled,
    gameday_kind, is_requirement, need, same_person,
};
use crate::acceptance::COLUMNS;
use crate::hit_gate::{self, Refusal};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::EVIDENCE;
use crate::python;
use crate::text::{Piece, Text, text};

#[cfg(test)]
thread_local! {
    /// Per thread, `CLASSES_READ` counts the floor items whose class [`by_class`] reads and
    /// `ITEMS_GROUPED` those it places under a class. `TABLE_SEARCHES` counts the searches of the
    /// record's class table for an item's class, `BYTES_COMPARED` the pairs of bytes that
    /// [`runs_in`] compares, each pair once where it is tested for equality and then for order, and
    /// `CITATIONS_WRITTEN` the owed citations that [`sourced`] writes.
    static CLASSES_READ: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static ITEMS_GROUPED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static TABLE_SEARCHES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static BYTES_COMPARED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static CITATIONS_WRITTEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn counted(count: &'static std::thread::LocalKey<std::cell::Cell<u64>>, more: usize) {
    count.with(|held| held.set(held.get() + more as u64));
}

/// A fault's subject: `Of(words, name)` writes `words` and then `name` where the fault's sentence is
/// built.
struct Of<'a>(&'static str, &'a Text);

impl Piece for Of<'_> {
    fn push_to(&self, text: &mut Text) {
        text.push_str(self.0);
        text.push_text(self.1);
    }
}

fn fault(what: impl Piece) -> Refusal {
    Refusal::fault(text!(what))
}

/// The source that grades [`RUNBOOKS_ITEM`] over the runbooks the alarm catalog's rows name.
pub const RUNBOOKS_SOURCE: &str = "runbooks";

/// The one item that may cite [`RUNBOOKS_SOURCE`]. Its criterion names the runbook of every alarm
/// catalog row, a set the catalog states. The item `operator-procedures` speaks of every operator
/// action, of which the repository holds no inventory, so no source grades it.
pub const RUNBOOKS_ITEM: &str = "runbook-coverage";

fn string(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn among(value: &Value, members: &[&str]) -> bool {
    matches!(value, Value::String(text) if members.iter().any(|member| *text == *member))
}

/// Object keys are distinct, so equal counts and containment make the key set equal to `members`.
fn keys_are(object: &Object, members: &[&str]) -> bool {
    object.len() == members.len()
        && object
            .iter()
            .all(|(key, _)| members.iter().any(|member| *key == *member))
}

fn keys_in_order(object: &Object, members: &[&str]) -> bool {
    object.len() == members.len()
        && object
            .iter()
            .zip(members)
            .all(|((key, _), member)| *key == *member)
}

fn member<'a>(object: &'a Object, key: &str, what: impl Piece) -> Result<&'a Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| fault(text!(what, " holds no ", key)))
}

fn object(value: &Value, what: impl Piece) -> Result<&Object, Refusal> {
    match value {
        Value::Object(object) => Ok(object),
        other => Err(fault(text!(
            what,
            " is no object but ",
            python::type_name(other)
        ))),
    }
}

/// The start of the greatest suffix of `needle` and that suffix's period, under the order of bytes,
/// or under its reverse where `reversed` holds.
fn greatest_suffix(
    needle: &[u8],
    reversed: bool,
    same: &impl Fn(u8, u8) -> bool,
) -> (usize, usize) {
    let (mut start, mut at, mut run, mut period) = (0, 0, 1, 1);
    while at + run < needle.len() {
        let (next, held) = (needle[at + run], needle[start + run - 1]);
        if same(next, held) {
            if run == period {
                at += period;
                run = 1;
            } else {
                run += 1;
            }
        } else if (next < held) != reversed {
            at += run;
            run = 1;
            period = at + 1 - start;
        } else {
            start = at + 1;
            at = start;
            run = 1;
            period = 1;
        }
    }
    (start, period)
}

/// Whether the bytes of `needle` stand side by side in `text`. The search cuts `needle` at the later
/// start of its two greatest suffixes, and at each start matches the part behind the cut forward and
/// then the part ahead of it backward. A mismatch behind the cut moves the start on by one more than
/// the count of bytes that match behind the cut. A mismatch ahead of the cut moves the start on by
/// the needle's period where the part ahead of the cut repeats one period later, and by one more
/// than the longer of the two parts otherwise. It keeps indices alone, and one call compares at most
/// `2 * text.len() + 5 * needle.len()` pairs of bytes. A move by the period leaves the first
/// `needle.len() - period` bytes known to match at the new start: the forward match starts behind
/// them. The backward match stops at them and succeeds immediately when they reach the cut. A
/// mismatch behind the cut clears the count.
fn runs_in(text: &[u8], needle: &[u8]) -> bool {
    let (long, short) = (text.len(), needle.len());
    if short > long {
        return false;
    }
    let same = |left: u8, right: u8| {
        #[cfg(test)]
        counted(&BYTES_COMPARED, 1);
        left == right
    };
    let (first, second) = (
        greatest_suffix(needle, false, &same),
        greatest_suffix(needle, true, &same),
    );
    let (cut, period) = if first.0 > second.0 { first } else { second };
    let ahead = |at: usize, until: usize| {
        let mut left = cut;
        while left > until && same(needle[left - 1], text[at + left - 1]) {
            left -= 1;
        }
        left <= until
    };
    let behind = |at: usize, from: usize| {
        let mut right = from;
        while right < short && same(needle[right], text[at + right]) {
            right += 1;
        }
        right
    };
    let repeats = (0..cut).all(|at| same(needle[at], needle[at + period]));
    let (mut at, mut known) = (0, 0);
    while at <= long - short {
        let right = behind(at, cut.max(known));
        if right < short {
            at += right + 1 - cut;
            known = 0;
        } else if ahead(at, known) {
            return true;
        } else if repeats {
            at += period;
            known = short - period;
        } else {
            at += cut.max(short - cut) + 1;
        }
    }
    false
}

/// Python's `in` for a text of the bytes `member`: a key of an object, an array member that is that
/// text, or a substring of a text. Any other container is a fault.
fn holds(container: &Value, member: &[u8], what: impl FnOnce() -> Text) -> Result<bool, Refusal> {
    match container {
        Value::Object(object) => Ok(object.iter().any(|(key, _)| key.as_bytes() == member)),
        Value::Array(items) => Ok(items
            .iter()
            .any(|item| matches!(item, Value::String(text) if text.as_bytes() == member))),
        Value::String(text) => Ok(runs_in(text.as_bytes(), member)),
        other => Err(fault(text!(
            what(),
            " is no object, array or text but ",
            python::type_name(other)
        ))),
    }
}

fn needed<T>(value: Option<T>, message: impl FnOnce() -> Text) -> Result<T, Refusal> {
    match value {
        Some(value) => Ok(value),
        None => Err(need(false, message, SUBJECT).expect_err("need refuses false")),
    }
}

/// A miss in `table`, which every `value` other than a text is, reads as null, so it matches a null
/// `kind` alone.
fn paired(table: &[(&str, &str)], value: Option<&Text>, kind: &Value) -> bool {
    match table
        .iter()
        .find(|(name, _)| value.is_some_and(|value| *value == *name))
    {
        Some((_, paired)) => among(kind, &[paired]),
        None => matches!(kind, Value::Null),
    }
}

fn classes(record: &Object) -> Result<&Value, Refusal> {
    member(record, "classes", "the readiness record")
}

/// `class_row` looks up a text class in the record's classes and returns `Ok(None)` on a miss or for
/// another scalar. An array or object class is a fault, because it is unhashable.
fn class_row<'a>(record: &'a Object, class: &Value) -> Result<Option<&'a Object>, Refusal> {
    let rows = object(classes(record)?, "the readiness record's classes")?;
    let row = match class {
        Value::String(class) => {
            #[cfg(test)]
            counted(&TABLE_SEARCHES, 1);
            rows.get_text(class)
        }
        Value::Array(_) | Value::Object(_) => {
            return Err(fault(
                "an item's class is an array or an object, which names no row",
            ));
        }
        _ => None,
    };
    row.map(|row| object(row, "a class row")).transpose()
}

fn acceptance_classes(ctx: &Context) -> Result<&Value, Refusal> {
    let acceptance = object(&ctx.acceptance, "the acceptance record")?;
    member(acceptance, "classes", "the acceptance record")
}

fn acceptance_class<'a>(classes: &'a Value, class: &Text) -> Result<&'a Object, Refusal> {
    let classes = object(classes, "the acceptance record's classes")?;
    let row = classes
        .get_text(class)
        .ok_or_else(|| fault(text!("the acceptance record holds no class ", class)))?;
    object(row, Of("acceptance class ", class))
}

fn profiled(ctx: &Context, profile: &Text) -> Result<bool, Refusal> {
    let fis = object(&ctx.fis, "the fault-injection profiles")?;
    let profiles = member(fis, "profiles", "the fault-injection profiles")?;
    holds(profiles, profile.as_bytes(), || {
        text!("the fault-injection profiles' profiles")
    })
}

/// Refuses an item whose `source` is outside the grammar or names evidence of another kind than the
/// item's `kind`. A null `source` passes for any `kind`; the source `review` requires the kind
/// `review`, and a review item cites `review`, a gate or nothing. A safety or retention floor item of
/// evidence kind in a class delegated to acceptance cites its own cell of the acceptance record or
/// nothing. For other sources, the prefix before the first `:` selects the rule: `gate`,
/// `acceptance`, which splits its suffix at the first `/` into class and column, `record`,
/// `runbook`, `gameday`, and `fis`. The exact sources `hit-gate` and [`RUNBOOKS_SOURCE`], which
/// [`RUNBOOKS_ITEM`] of the kind `rehearsal` cites, also select a rule. `item_source`
/// refuses every other form.
pub fn item_source(
    item: &Object,
    record: &Object,
    ctx: &Context,
    runbook_ids: &BTreeSet<Text>,
) -> Result<(), Refusal> {
    sourced(item, record, ctx, runbook_ids, None)
}

/// `sourced` holds the rules of [`item_source`]. `row` is the class row of the item's class where the
/// caller has found it in the record's class table, and `sourced` looks the class up otherwise. A
/// caller with a null class passes `None`, so a source rule that reads the class table still reads
/// it and faults where the record holds no table.
fn sourced(
    item: &Object,
    record: &Object,
    ctx: &Context,
    runbook_ids: &BTreeSet<Text>,
    row: Option<&Object>,
) -> Result<(), Refusal> {
    let id = member(item, "id", "the item")?;
    let name = || python::str_of(id);
    let kind = member(item, "kind", "the item")?;
    let cited = member(item, "source", "the item")?;
    need(
        matches!(cited, Value::Null) || filled(cited),
        || text!("item ", name(), " source is neither null nor a text"),
        SUBJECT,
    )?;
    let source = match cited {
        Value::String(source) => Some(source),
        _ => None,
    };
    need(
        !among(kind, &["review"])
            || source.is_none_or(|source| {
                *source == "review" || source.as_bytes().starts_with(b"gate:")
            }),
        || {
            text!(
                "item ",
                name(),
                " is a review item whose source ",
                python::repr(cited),
                " is a machine receipt"
            )
        },
        SUBJECT,
    )?;
    let Some(source) = source.filter(|source| **source != "review") else {
        return need(
            source.is_none() || among(kind, &["review"]),
            || {
                text!(
                    "item ",
                    name(),
                    " cites a reviewer but is of kind ",
                    python::str_of(kind)
                )
            },
            SUBJECT,
        );
    };
    let (head, rest) = source.partition(b':');
    let class = member(item, "class", "the item")?;
    let floor = member(item, "floor", "the item")?;
    let row = match row {
        Some(row) => Some(row),
        None => class_row(record, class)?,
    };
    let delegated = match row {
        Some(row) => row
            .get("delegated")
            .is_some_and(|by| among(by, &[DELEGATE])),
        None => false,
    };
    let own = || {
        #[cfg(test)]
        counted(&CITATIONS_WRITTEN, 1);
        text!(
            DELEGATE,
            ":",
            python::str_of(class),
            "/",
            python::str_of(floor)
        )
    };
    // `check_item` passes the row it read under a text class, and `class_row` returns a row for a
    // text class alone, so `class` is a text where `delegated` is true. The rule calls `cites_own`
    // when `delegated` is true, `floor` is `safety` or `retention`, and `kind` belongs to
    // `EVIDENCE`. The string arm handles that call, and the other arm makes the match total.
    let cites_own = || match (class, floor) {
        (Value::String(class), Value::String(floor)) => {
            let cited = source.as_bytes().strip_prefix(DELEGATE.as_bytes());
            let cited = cited.and_then(|cited| cited.strip_prefix(b":"));
            let cited = cited.and_then(|cited| cited.strip_prefix(class.as_bytes()));
            cited.and_then(|cited| cited.strip_prefix(b"/")) == Some(floor.as_bytes())
        }
        _ => *source == own(),
    };
    need(
        !delegated
            || !among(floor, &["safety", "retention"])
            || !among(kind, &EVIDENCE)
            || cites_own(),
        || {
            text!(
                "item ",
                name(),
                " is a ",
                python::str_of(floor),
                " floor item of acceptance class ",
                python::str_of(class),
                ", so it cites ",
                own(),
                " or is an open gap, and cites ",
                source
            )
        },
        SUBJECT,
    )?;
    if head == "gate" {
        need(
            GATES.iter().any(|gate| rest == *gate),
            || {
                text!(
                    "item ",
                    name(),
                    " cites gate ",
                    rest.repr(),
                    ", which is no gate"
                )
            },
            SUBJECT,
        )?;
        need(
            matches!(id, Value::String(id) if *id == rest)
                && among(floor, &["activation"])
                && paired(&ACTIVATION, Some(&rest), kind),
            || {
                text!(
                    "item ",
                    name(),
                    " cites ",
                    source,
                    ": a gate source belongs to the activation floor item named for that gate, of the ",
                    "kind ACTIVATION gives it"
                )
            },
            SUBJECT,
        )
    } else if head == DELEGATE {
        let (cited_class, column) = rest.partition(b'/');
        need(
            matches!(class, Value::String(class) if *class == cited_class)
                && delegated
                && COLUMNS.iter().any(|name| column == *name)
                && among(kind, &EVIDENCE),
            || {
                text!(
                    "item ",
                    name(),
                    " cites ",
                    source,
                    ": an acceptance item reads one acceptance kind cell of its own delegated class"
                )
            },
            SUBJECT,
        )?;
        let accepted = acceptance_class(acceptance_classes(ctx)?, &cited_class)?;
        let cold = column == "retention"
            && python::truthy(member(
                accepted,
                "cold",
                Of("acceptance class ", &cited_class),
            )?);
        need(
            !cold,
            || {
                text!(
                    "item ",
                    name(),
                    " cites the retention of ",
                    &cited_class,
                    ", which starts cold and claims no retention"
                )
            },
            SUBJECT,
        )?;
        let evidence = object(
            member(accepted, "evidence", Of("acceptance class ", &cited_class))?,
            Of("the evidence of acceptance class ", &cited_class),
        )?;
        let cell = match kind {
            Value::String(kind) => evidence.get_text(kind),
            _ => None,
        };
        let cites = match cell {
            Some(cell) => holds(cell, column.as_bytes(), || {
                text!("an evidence cell of ", &cited_class)
            })?,
            None => false,
        };
        need(
            cites,
            || {
                text!(
                    "item ",
                    name(),
                    " cites ",
                    source,
                    " under ",
                    python::str_of(kind),
                    ", a cell the acceptance record cites nothing in"
                )
            },
            SUBJECT,
        )
    } else if head == "record" {
        let entry = ctx
            .catalog
            .get_text(&rest)
            .filter(|entry| !matches!(entry, Value::Null));
        let entry = needed(entry, || {
            text!(
                "item ",
                name(),
                " cites catalog record ",
                rest.repr(),
                ", which the catalog lacks"
            )
        })?;
        let job = member(
            object(entry, Of("catalog record ", &rest))?,
            "job",
            Of("catalog record ", &rest),
        )?;
        if matches!(job, Value::Array(_) | Value::Object(_)) {
            return Err(fault(text!(
                "the job of catalog record ",
                &rest,
                " is an array or an object, which names no kind"
            )));
        }
        need(
            paired(
                &JOB_KINDS,
                match job {
                    Value::String(job) => Some(job),
                    _ => None,
                },
                kind,
            ),
            || {
                text!(
                    "item ",
                    name(),
                    " cites record ",
                    &rest,
                    " of job ",
                    python::str_of(job),
                    ", which is no ",
                    python::str_of(kind),
                    " evidence"
                )
            },
            SUBJECT,
        )?;
        need(
            !ctx.acceptance_cited.ids.contains(&rest),
            || {
                text!(
                    "item ",
                    name(),
                    " cites ",
                    &rest,
                    ", whose receipt has two homes: the acceptance record cites it"
                )
            },
            SUBJECT,
        )
    } else if *source == RUNBOOKS_SOURCE {
        need(
            among(kind, &["rehearsal"]) && among(id, &[RUNBOOKS_ITEM]),
            || {
                text!(
                    "item ",
                    name(),
                    " cites ",
                    source,
                    ": the source grades the rehearsal item ",
                    RUNBOOKS_ITEM,
                    " over the runbooks the alarm catalog's rows name"
                )
            },
            SUBJECT,
        )
    } else if head == "runbook" {
        need(
            among(kind, &["rehearsal"]) && runbook_ids.contains(&rest),
            || {
                text!(
                    "item ",
                    name(),
                    " cites ",
                    source,
                    ": a runbook item is a rehearsal of an index entry"
                )
            },
            SUBJECT,
        )
    } else if head == GAMEDAY {
        let found = gameday_kind(&rest, ctx)?;
        let found = needed(found, || {
            text!(
                "item ",
                name(),
                " cites ",
                source,
                ", which names no package of the game-day catalog"
            )
        })?;
        need(
            python::equal(&found, kind),
            || {
                text!(
                    "item ",
                    name(),
                    " cites ",
                    source,
                    ": a game-day item is of the evidence kind its package's mode produces, a ",
                    "tabletop rehearsal and a staging run staging"
                )
            },
            SUBJECT,
        )
    } else if *source == "hit-gate" || head == "fis" {
        let profiled = among(kind, &["hardware"]) && (head != "fis" || profiled(ctx, &rest)?);
        need(
            profiled,
            || {
                text!(
                    "item ",
                    name(),
                    " cites ",
                    source,
                    ": a hit-gate or fault-injection item is hardware evidence of a named profile"
                )
            },
            SUBJECT,
        )
    } else {
        need(
            false,
            || {
                text!(
                    "item ",
                    name(),
                    " cites ",
                    python::repr(cited),
                    ", which names no source this record grades"
                )
            },
            SUBJECT,
        )
    }
}

/// What an item's class names in the record's class table.
enum Named<'a> {
    /// A null class, which reads an empty class row.
    Absent,
    /// The row that an object table holds under the class, and the class.
    Row(&'a Value, &'a Text),
    /// A table that is an array or a text and holds the class as a member or a run of its code
    /// points. Reading the class's row from such a table is a fault.
    Listed(&'a Value),
}

/// Checks the criterion and domain, then the class, the requirement's form, the requirement against
/// the class row, the kind, the applicability, the floor of an item that reads not applicable, the
/// exclusions, the invalidators, the age, the floor and the gap owner, then the source through
/// [`item_source`]. A null class reads an empty class row.
pub fn check_item(
    item: &Object,
    record: &Object,
    ctx: &Context,
    runbook_ids: &BTreeSet<Text>,
) -> Result<(), Refusal> {
    let id = member(item, "id", "the item")?;
    let name = || python::str_of(id);
    let class = member(item, "class", "the item")?;
    let kind = member(item, "kind", "the item")?;
    need(
        filled(member(item, "criterion", "the item")?),
        || text!("item ", name(), " has no criterion"),
        SUBJECT,
    )?;
    let domain = member(item, "domain", "the item")?;
    need(
        among(domain, &DOMAINS),
        || {
            text!(
                "item ",
                name(),
                " domain ",
                python::repr(domain),
                " is none of ",
                listed(DOMAINS)
            )
        },
        SUBJECT,
    )?;
    let named = match class {
        Value::Null => Some(Named::Absent),
        Value::String(class) => match classes(record)? {
            Value::Object(rows) => {
                #[cfg(test)]
                counted(&TABLE_SEARCHES, 1);
                rows.get_text(class).map(|row| Named::Row(row, class))
            }
            table => holds(table, class.as_bytes(), || {
                text!("the readiness record's classes")
            })?
            .then_some(Named::Listed(table)),
        },
        _ => None,
    };
    let named = needed(named, || text!("item ", name(), " names no class row"))?;
    let requirement = member(item, "requirement", "the item")?;
    need(
        matches!(requirement, Value::String(requirement) if is_requirement(requirement)),
        || text!("item ", name(), " names no requirement"),
        SUBJECT,
    )?;
    let empty = Object::new();
    let (row, found) = match named {
        Named::Absent => (&empty, None),
        Named::Row(row, class) => {
            let row = object(row, Of("class row ", class))?;
            (row, Some(row))
        }
        Named::Listed(table) => {
            return Err(fault(text!(
                "the readiness record's classes is no object but ",
                python::type_name(table)
            )));
        }
    };
    let required = row.get("requirement").unwrap_or(&Value::Null);
    need(
        !python::truthy(required) || python::equal(requirement, required),
        || {
            text!(
                "item ",
                name(),
                " names ",
                python::str_of(requirement),
                ", but its class ",
                python::str_of(class),
                " evidences ",
                python::str_of(required)
            )
        },
        SUBJECT,
    )?;
    need(
        among(kind, &KINDS),
        || {
            text!(
                "item ",
                name(),
                " kind ",
                python::repr(kind),
                " is none of ",
                listed(KINDS)
            )
        },
        SUBJECT,
    )?;
    let applicability = member(item, "applicability", "the item")?;
    need(
        applicable(applicability),
        || {
            text!(
                "item ",
                name(),
                " applicability is neither applicable nor {not_applicable, approver}"
            )
        },
        SUBJECT,
    )?;
    let waived = !among(applicability, &["applicable"]);
    let floor = member(item, "floor", "the item")?;
    need(
        !waived || matches!(floor, Value::Null) || among(floor, &["retention"]),
        || {
            text!(
                "item ",
                name(),
                " is a ",
                python::str_of(floor),
                " floor item, and only an item off the floors or on the retention floor may read not ",
                "applicable"
            )
        },
        SUBJECT,
    )?;
    let excluded = match (waived, kind) {
        (false, Value::String(kind)) => match row.get("excluded") {
            Some(excluded) => holds(excluded, kind.as_bytes(), || {
                text!("the exclusions of class row ", python::str_of(class))
            })?,
            None => false,
        },
        _ => false,
    };
    need(
        !excluded,
        || {
            text!(
                "item ",
                name(),
                " is an applicable ",
                python::str_of(kind),
                " item of class ",
                python::str_of(class),
                ", which excludes ",
                python::str_of(kind)
            )
        },
        SUBJECT,
    )?;
    let invalidators = member(item, "invalidators", "the item")?;
    let labelled = distinct_texts(invalidators)
        && python::iterated(invalidators).is_some_and(|labels| {
            labels
                .iter()
                .all(|label| INVALIDATORS.iter().any(|(name, _)| among(label, &[name])))
        });
    need(
        labelled,
        || {
            text!(
                "item ",
                name(),
                " invalidators are no distinct list of ",
                listed(INVALIDATORS.iter().map(|(name, _)| *name))
            )
        },
        SUBJECT,
    )?;
    let age = member(item, "max_age_days", "the item")?;
    need(
        matches!(age, Value::Null) || hit_gate::integer(age, Some(&Integer::from(1u64)), None),
        || text!("item ", name(), " max_age_days"),
        SUBJECT,
    )?;
    need(
        matches!(floor, Value::Null) || among(floor, &FLOORS),
        || {
            text!(
                "item ",
                name(),
                " floor ",
                python::repr(floor),
                " is none of ",
                listed(FLOORS)
            )
        },
        SUBJECT,
    )?;
    need(
        filled(member(item, "gap_owner", "the item")?),
        || text!("item ", name(), " names no gap owner"),
        SUBJECT,
    )?;
    sourced(item, record, ctx, runbook_ids, found)
}

type ByFloor<'a> = [(&'static str, Vec<&'a Object>)];

fn on<'a>(by_floor: &'a ByFloor<'_>, floor: &str) -> &'a [&'a Object] {
    by_floor
        .iter()
        .find(|(name, _)| *name == floor)
        .map(|(_, held)| held.as_slice())
        .unwrap_or_else(|| panic!("the floors hold {floor}"))
}

fn field<'a>(item: &'a Object, key: &str) -> &'a Value {
    item.get(key)
        .unwrap_or_else(|| panic!("a checked item holds {key}"))
}

fn ids<'a, 'b: 'a>(items: impl IntoIterator<Item = &'a &'b Object>) -> Value {
    Value::Array(
        items
            .into_iter()
            .map(|item| field(item, "id").clone())
            .collect(),
    )
}

/// A text's members are its code points, each a text of one code point. The check counts the bytes
/// of the first kind: a code point takes four bytes at most, so a kind of more than four bytes holds
/// more than one code point, and the members of a text are never the kinds.
const _: () = assert!(KINDS[0].len() > 4);

/// Returns `Ok(true)` when the set of exclusions equals [`KINDS`]: the members of an array or the
/// keys of an object. A text returns `Ok(false)`. A non-iterable `excluded` value or an array or
/// object member of an array produces a fault.
fn excludes_every_kind(excluded: &Value, class: &Text) -> Result<bool, Refusal> {
    match excluded {
        Value::Array(members) => {
            let mut seen = [false; KINDS.len()];
            let mut stray = false;
            for member in members {
                match member {
                    Value::Array(_) | Value::Object(_) => {
                        return Err(fault(text!(
                            "an exclusion of class row ",
                            class,
                            " is an array or an object, which no set holds"
                        )));
                    }
                    Value::String(kind) => match KINDS.iter().position(|name| *kind == *name) {
                        Some(at) => seen[at] = true,
                        None => stray = true,
                    },
                    _ => stray = true,
                }
            }
            Ok(!stray && seen.iter().all(|seen| *seen))
        }
        Value::Object(members) => Ok(keys_are(members, &KINDS)),
        Value::String(_) => Ok(false),
        other => Err(fault(text!(
            "the exclusions of class row ",
            class,
            " are ",
            python::type_name(other),
            ", which has no members"
        ))),
    }
}

/// `by_class` groups floor items under the text of their class, each group in the items' order.
fn by_class<'a>(held: &[&'a Object]) -> BTreeMap<&'a Text, Vec<&'a Object>> {
    let mut groups: BTreeMap<&Text, Vec<&Object>> = BTreeMap::new();
    for item in held {
        #[cfg(test)]
        counted(&CLASSES_READ, 1);
        if let Value::String(class) = field(item, "class") {
            #[cfg(test)]
            counted(&ITEMS_GROUPED, 1);
            groups.entry(class).or_default().push(item);
        }
    }
    groups
}

fn check_floors(record: &Object, ctx: &Context, by_floor: &ByFloor<'_>) -> Result<(), Refusal> {
    let empty: Vec<&str> = by_floor
        .iter()
        .filter(|(_, held)| held.is_empty())
        .map(|(floor, _)| *floor)
        .collect();
    need(
        empty.is_empty(),
        || text!("floors ", listed(&empty), " hold no item"),
        SUBJECT,
    )?;
    // `check_items` holds the item ids to distinct texts ahead of this rule, so as many items as
    // gates, with each gate cited by the item of its name, are the gates' items and no others.
    let gated = on(by_floor, "activation");
    let cited = |gate: &str| {
        gated.iter().any(|item| {
            among(field(item, "id"), &[gate])
                && matches!(field(item, "source"), Value::String(source)
                    if source.as_bytes().strip_prefix(b"gate:") == Some(gate.as_bytes()))
        })
    };
    need(
        gated.len() == ACTIVATION.len() && ACTIVATION.iter().all(|(gate, _)| cited(gate)),
        || {
            text!(
                "the activation floor is not the items of gates ",
                listed(ACTIVATION.iter().map(|(gate, _)| *gate))
            )
        },
        SUBJECT,
    )?;
    for (floor, required) in FLOOR_ITEMS {
        let held = on(by_floor, floor);
        let missing: Vec<Text> = required
            .iter()
            .filter(|(name, kind)| {
                let found = held.iter().find(|item| among(field(item, "id"), &[name]));
                !found.is_some_and(|item| among(field(item, "kind"), &[kind]))
            })
            .map(|(name, kind)| text!(*name, " (", *kind, ")"))
            .collect();
        need(
            missing.is_empty(),
            || {
                text!(
                    "the ",
                    floor,
                    " floor lacks ",
                    listed(&missing),
                    ": it holds each item FLOOR_ITEMS names at its kind"
                )
            },
            SUBJECT,
        )?;
    }
    let acceptance = acceptance_classes(ctx)?;
    let rows = object(classes(record)?, "the readiness record's classes")?;
    let safety_of = by_class(on(by_floor, "safety"));
    let retention_of = by_class(on(by_floor, "retention"));
    for (name, row) in rows.iter() {
        let row = object(row, Of("class row ", name))?;
        let delegated = member(row, "delegated", Of("class row ", name))?;
        let warm_or_cold = among(delegated, &[DELEGATE]);
        let cold = warm_or_cold
            && python::truthy(member(
                acceptance_class(acceptance, name)?,
                "cold",
                Of("acceptance class ", name),
            )?);
        let safety = safety_of.get(name).map(Vec::as_slice).unwrap_or_default();
        let retention = retention_of
            .get(name)
            .map(Vec::as_slice)
            .unwrap_or_default();
        need(
            !cold || retention.is_empty(),
            || {
                text!(
                    "class ",
                    name,
                    " starts cold and claims no retention, but holds retention floor items ",
                    python::str_of(&ids(retention))
                )
            },
            SUBJECT,
        )?;
        let waived: Vec<&Object> = retention
            .iter()
            .copied()
            .filter(|item| !among(field(item, "applicability"), &["applicable"]))
            .collect();
        need(
            !warm_or_cold || waived.is_empty(),
            || {
                text!(
                    "class ",
                    name,
                    " is a warm acceptance class, so its retention floor items ",
                    python::str_of(&ids(&waived)),
                    " cannot read not applicable"
                )
            },
            SUBJECT,
        )?;
        let own = matches!(delegated, Value::Null) || warm_or_cold;
        if !own {
            continue;
        }
        let excluded = member(row, "excluded", Of("class row ", name))?;
        if excludes_every_kind(excluded, name)? {
            continue;
        }
        let floors: &[(&str, &[&Object])] = if cold {
            &[("safety", safety)]
        } else {
            &[("safety", safety), ("retention", retention)]
        };
        for (floor, held) in floors {
            let distinct: BTreeSet<&Text> = held
                .iter()
                .map(|item| match field(item, "kind") {
                    Value::String(kind) => kind,
                    other => panic!("a checked item kind is a text, not {other:?}"),
                })
                .collect();
            need(
                !held.is_empty() && distinct.len() == held.len(),
                || {
                    text!(
                        "class ",
                        name,
                        " holds ",
                        held.len(),
                        " ",
                        *floor,
                        " floor items, not at least one and at most one per kind"
                    )
                },
                SUBJECT,
            )?;
        }
        let simulated = !matches!(delegated, Value::Null)
            || holds(excluded, b"simulation", || {
                text!("the exclusions of class row ", name)
            })?
            || safety
                .iter()
                .any(|item| among(field(item, "kind"), &["simulation"]));
        need(
            simulated,
            || {
                text!(
                    "class ",
                    name,
                    " holds no simulation safety floor item: a staging safety item stands beside its ",
                    "safety column"
                )
            },
            SUBJECT,
        )?;
    }
    Ok(())
}

/// `check_items` returns the pair `(report, reasons)` for a record whose `items` and `floors` pass.
/// The report holds `domains`, `floors`, `not_applicable` and `gaps` in that order. The reasons hold
/// `evidence-age`, a sentence for each item with a null `max_age_days` in list order, then
/// `authority`, a sentence for each waiver with a null approver in the order of `not_applicable`.
///
/// The rules run in this order: the item list's shape, distinct ids, [`check_item`] for each item in
/// list order, an item in every domain of [`DOMAINS`], the keys of `floors` in the order of
/// [`FLOORS`] with a filled meaning each, then the floor rules.
///
/// `check_items` returns a fault for a record that lacks `items` or `floors` and for each fault of
/// [`check_item`]. The floor rules add these faults, each where the rule that reads the member is
/// reached: an acceptance record that is no object or lacks `classes`; a record's `classes` that is
/// absent or no object; a class row that is no object or lacks `delegated`; for a class row
/// delegated to `acceptance`, acceptance `classes` that are no object or lack that class, and an
/// acceptance class that is no object or lacks `cold`; and for a class row whose `delegated` is null
/// or `acceptance`, an absent `excluded`, one that is a number, a boolean or null, or an array that
/// holds an array or an object. The floor rules accept any JSON type for `delegated` and `cold`.
///
/// Every value of `record` and `ctx` nests within [`crate::json::MAX_DEPTH`] levels, the bound of
/// the crate's JSON reader.
pub fn check_items(
    record: &Object,
    ctx: &Context,
    runbook_ids: &BTreeSet<Text>,
) -> Result<(Object, Object), Refusal> {
    let items = member(record, "items", "the readiness record")?;
    let floors = member(record, "floors", "the readiness record")?;
    let items: Vec<&Object> = needed(
        match items {
            Value::Array(items) if !items.is_empty() => items
                .iter()
                .map(|item| match item {
                    Value::Object(item) if keys_are(item, &ITEM_KEYS) => Some(item),
                    _ => None,
                })
                .collect(),
            _ => None,
        },
        || text!("items are no list of ", listed(ITEM_KEYS), " objects"),
    )?;
    let mut seen = BTreeSet::new();
    let distinct = items.iter().all(|item| {
        let id = field(item, "id");
        filled(id) && matches!(id, Value::String(id) if seen.insert(id))
    });
    need(
        distinct,
        || text!("item ids are no distinct texts"),
        SUBJECT,
    )?;
    for item in &items {
        check_item(item, record, ctx, runbook_ids)?;
    }
    let mut by_domain = Object::new();
    let mut empty = Vec::new();
    for domain in DOMAINS {
        let held = ids(items
            .iter()
            .filter(|item| among(field(item, "domain"), &[domain])));
        if !python::truthy(&held) {
            empty.push(domain);
        }
        by_domain.insert(domain, held);
    }
    need(
        empty.is_empty(),
        || text!("domains ", listed(&empty), " hold no item"),
        SUBJECT,
    )?;
    let meant = matches!(floors, Value::Object(floors)
        if keys_in_order(floors, &FLOORS)
            && floors.iter().all(|(_, meaning)| filled(meaning)));
    need(
        meant,
        || text!("floors are not ", listed(FLOORS), " with a meaning each"),
        SUBJECT,
    )?;
    let by_floor: Vec<(&'static str, Vec<&Object>)> = FLOORS
        .iter()
        .map(|floor| {
            let held = items
                .iter()
                .copied()
                .filter(|item| among(field(item, "floor"), &[floor]))
                .collect();
            (*floor, held)
        })
        .collect();
    check_floors(record, ctx, &by_floor)?;
    let mut waived = Object::new();
    let mut gaps = Object::new();
    let mut unapproved = Vec::new();
    for item in &items {
        let Value::String(id) = field(item, "id") else {
            panic!("a checked item id is a text");
        };
        match field(item, "applicability") {
            waiver @ Value::Object(reason) => {
                if matches!(field(reason, "approver"), Value::Null) {
                    unapproved.push(Value::String(text!(
                        "item ",
                        id,
                        " reads not applicable with no approver: ",
                        python::str_of(field(reason, "not_applicable"))
                    )));
                }
                waived.insert(id.clone(), waiver.clone());
            }
            _ if matches!(field(item, "source"), Value::Null) => {
                gaps.insert(id.clone(), field(item, "gap_owner").clone());
            }
            _ => {}
        }
    }
    let mut floors = Object::new();
    for (floor, held) in &by_floor {
        floors.insert(*floor, ids(held));
    }
    let undefined = items
        .iter()
        .filter(|item| matches!(field(item, "max_age_days"), Value::Null))
        .map(|item| {
            Value::String(text!(
                "POLICY UNDEFINED: item ",
                python::str_of(field(item, "id")),
                " has a null max_age_days"
            ))
        })
        .collect();
    let mut report = Object::new();
    report.insert("domains", Value::Object(by_domain));
    report.insert("floors", Value::Object(floors));
    report.insert("not_applicable", Value::Object(waived));
    report.insert("gaps", Value::Object(gaps));
    let mut reasons = Object::new();
    reasons.insert("evidence-age", Value::Array(undefined));
    reasons.insert("authority", Value::Array(unapproved));
    Ok((report, reasons))
}

/// `check_launch` returns an object whose one member, `authority`, lists the authority gate's
/// reasons: a sentence for each null role in the order of [`ROLES`], then one sentence where both
/// roles are set and [`same_person`] reads them as one.
///
/// `check_launch` looks up `waves` and then `authority` before validating their values in that same
/// order. `waves` holds exactly the keys `unit`, `order` and `authorization`, in any order: the unit
/// `az-color`, an order of one or more distinct filled texts, and the list [`AUTHORIZATION`].
/// `authority` holds the keys of [`ROLES`] in their order, each null or a filled text.
///
/// `check_launch` returns a fault for a record that lacks `waves` or `authority`.
///
/// Every value of `record` nests within [`crate::json::MAX_DEPTH`] levels, the bound of the crate's
/// JSON reader.
pub fn check_launch(record: &Object) -> Result<Object, Refusal> {
    let waves = member(record, "waves", "the readiness record")?;
    let authority = member(record, "authority", "the readiness record")?;
    let planned = matches!(waves, Value::Object(waves)
        if keys_are(waves, &["authorization", "order", "unit"])
            && among(field(waves, "unit"), &["az-color"])
            && distinct_texts(field(waves, "order"))
            && matches!(field(waves, "authorization"), Value::Array(keys)
                if keys.len() == AUTHORIZATION.len()
                    && keys.iter().zip(AUTHORIZATION).all(|(key, name)| among(key, &[name]))));
    need(
        planned,
        || {
            text!(
                "waves are not one az-color unit at a time in an order, each authorized by ",
                listed(AUTHORIZATION)
            )
        },
        SUBJECT,
    )?;
    let roles = needed(
        match authority {
            Value::Object(roles)
                if keys_in_order(roles, &ROLES)
                    && roles
                        .iter()
                        .all(|(_, held)| matches!(held, Value::Null) || filled(held)) =>
            {
                Some(roles)
            }
            _ => None,
        },
        || {
            text!(
                "authority is not the roles ",
                listed(ROLES),
                ", each null or a role"
            )
        },
    )?;
    let mut reasons: Vec<Value> = roles
        .iter()
        .filter(|(_, held)| matches!(held, Value::Null))
        .map(|(role, _)| Value::String(text!("authority role ", role, " is null")))
        .collect();
    if let (Value::String(launch), Value::String(risk)) =
        (field(roles, "launch"), field(roles, "risk"))
        && same_person(launch, risk)
    {
        reasons.push(string(
            "authority roles launch and risk name one role, and the launch authority is never the only \
             accepter of the residual risk",
        ));
    }
    let mut launch = Object::new();
    launch.insert("authority", Value::Array(reasons));
    Ok(launch)
}

#[cfg(test)]
#[path = "items_tests.rs"]
mod tests;
