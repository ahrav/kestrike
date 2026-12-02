//! The committed readiness context: a [`Context`] and seven further members that the readiness
//! gates, grades and adapters read. [`context`] parses the acceptance record, the fault-injection
//! profiles and the game-day catalog from the bytes its caller's `files` returns. The caller's
//! `accepted` reads the hardware manifest a second time, and its `quint` reads the Quint manifest a
//! second time; [`context`] refuses where the SHA-256 of the bytes it holds differs from the digest
//! the acceptance context took.

use std::path::Path;

use super::{Context, END, PINS, acceptance_cited};
use crate::acceptance::{self, QUINT};
use crate::hit_gate::{ObligationIds, Refusal};
use crate::json::Value;
use crate::python;
use crate::recovery_packages;
use crate::text::{Text, text};

type Files = Vec<(&'static str, Option<Vec<u8>>)>;

/// `context` fills `document` and `context.catalog` with copies of `acceptance_ctx.document` and
/// `acceptance_ctx.catalog`.
#[derive(Clone, Debug)]
pub struct Committed {
    /// `context.catalog` is the acceptance context's catalog; `context.packages` is `None` until the
    /// caller sets it from the game-day catalog's check.
    pub context: Context,
    /// The first list the acceptance check returns.
    pub acceptance_gates: Vec<Text>,
    /// The acceptance context's hardware manifest.
    pub document: Value,
    /// The items the hit gate's check returns over `document` and the ids of the catalog.
    pub hit_gate_open: Vec<Text>,
    /// The Quint manifest's member `blocked`.
    pub quint_blocked: Value,
    /// The members of the `tests` of the catalog's record of [`END`], as [`python::iterated`] gives
    /// them, then the `test` of each of its `controls`, in order.
    pub end_cases: Vec<Value>,
    /// The acceptance context `accepted` returns.
    pub acceptance_ctx: acceptance::Context,
    /// The revision log of the measurement records that `accepted` returns beside the acceptance
    /// context, held as given.
    pub log: Value,
}

/// `context` calls `files`, `accepted`, `quint`, `checked` and `open` in that order, each at most
/// once: `files` for the pinned files, `accepted` for the acceptance context and its log, `quint` for
/// the Quint manifest's bytes, `checked` for the acceptance check over the parsed acceptance record
/// and the acceptance context, and `open` for the hit gate's check over the acceptance context's
/// manifest and the ids of its catalog. A refusal of any of the five ends the call with that refusal.
/// `root` becomes `context.root`. The caller's `files`, `accepted` and `quint` read the checkout at
/// `root`, and `accepted` takes its digests from the bytes it parsed; `context` compares those two
/// digests with the SHA-256 of the hardware manifest from `files` and of the Quint manifest from
/// `quint`.
pub fn context(
    root: &Path,
    files: impl FnOnce() -> Result<Vec<(&'static str, Option<Vec<u8>>)>, Refusal>,
    accepted: impl FnOnce() -> Result<(acceptance::Context, Value), Refusal>,
    quint: impl FnOnce() -> Result<Vec<u8>, Refusal>,
    checked: impl FnOnce(&Value, &acceptance::Context) -> Result<(Vec<Text>, Vec<Text>), Refusal>,
    open: impl FnOnce(&Value, &ObligationIds) -> Result<Vec<Text>, Refusal>,
) -> Result<Committed, Refusal> {
    let files = files()?;
    let fis = parsed(
        file(&files, "fis_profiles_sha256")?,
        "fault-injection profiles",
    )?;
    if !profiles(&fis) {
        return Err(Refusal::refused(text!(
            path("fis_profiles_sha256"),
            " holds no profiles map of profile objects"
        )));
    }
    let acceptance = parsed(file(&files, "acceptance_sha256")?, "acceptance record")?;
    let manifest = file(&files, "hardware_profiles_sha256")?;
    parsed(manifest, "hardware manifest")?;
    let (acceptance_ctx, log) = accepted()?;
    if manifest.map(python::hexdigest).as_ref() != Some(&acceptance_ctx.manifest_sha256) {
        return Err(changed(path("hardware_profiles_sha256")));
    }
    let quint_data = quint()?;
    if python::hexdigest(&quint_data) != acceptance_ctx.quint_sha256 {
        return Err(changed(QUINT));
    }
    let quint = recovery_packages::parse(&quint_data, &Text::from("Quint manifest"))?;
    let (acceptance_gates, _) = checked(&acceptance, &acceptance_ctx)?;
    let end = acceptance_ctx
        .catalog
        .get(END)
        .ok_or_else(|| Refusal::fault(text!("the catalog holds no record ", END)))?;
    let gamedays = file(&files, "gamedays_sha256")?;
    let acceptance_cited = acceptance_cited(&acceptance)?;
    let document = acceptance_ctx.document.clone();
    let ids: Vec<Value> = acceptance_ctx
        .catalog
        .iter()
        .map(|(id, _)| Value::String(id.clone()))
        .collect();
    let hit_gate_open = open(&document, &ObligationIds::of(&ids)?)?;
    let quint_blocked = blocked(quint)?;
    let end_cases = end_cases(end)?;
    let gamedays = gamedays
        .map(|data| recovery_packages::parse(data, &Text::from("game-day catalog")))
        .transpose()?;
    Ok(Committed {
        context: Context {
            files,
            acceptance,
            acceptance_cited,
            catalog: acceptance_ctx.catalog.clone(),
            fis,
            gamedays,
            packages: None,
            root: root.to_path_buf(),
        },
        acceptance_gates,
        document,
        hit_gate_open,
        quint_blocked,
        end_cases,
        acceptance_ctx,
        log,
    })
}

fn path(key: &str) -> &'static str {
    PINS.iter()
        .find(|(name, ..)| *name == key)
        .map(|(_, path, _)| *path)
        .expect("each key this module reads is a key of PINS")
}

fn changed(path: &str) -> Refusal {
    Refusal::refused(text!(path, " changed while the check read it"))
}

fn file<'f>(files: &'f Files, key: &str) -> Result<Option<&'f [u8]>, Refusal> {
    let mut held = files.iter().filter(|(name, _)| *name == key);
    match (held.next(), held.next()) {
        (Some((_, data)), None) => Ok(data.as_deref()),
        (None, _) => Err(Refusal::fault(text!(
            "the pinned files hold no member ",
            key
        ))),
        (Some(_), Some(_)) => Err(Refusal::fault(text!(
            "the pinned files hold the member ",
            key,
            " twice"
        ))),
    }
}

fn parsed(data: Option<&[u8]>, what: &str) -> Result<Value, Refusal> {
    match data {
        Some(data) => recovery_packages::parse(data, &Text::from(what)),
        None => Err(Refusal::refused(text!(
            what,
            " is not JSON: the file is absent"
        ))),
    }
}

fn profiles(fis: &Value) -> bool {
    let Value::Object(fis) = fis else {
        return false;
    };
    matches!(
        fis.get("profiles"),
        Some(Value::Object(profiles))
            if profiles.iter().all(|(_, profile)| matches!(profile, Value::Object(_)))
    )
}

fn blocked(quint: Value) -> Result<Value, Refusal> {
    let Value::Object(mut quint) = quint else {
        return Err(Refusal::fault(text!(
            "the Quint manifest is of type ",
            python::type_name(&quint),
            ", which holds no blocked"
        )));
    };
    quint
        .remove("blocked")
        .ok_or_else(|| Refusal::fault(text!("the Quint manifest holds no blocked")))
}

fn end_cases(end: &Value) -> Result<Vec<Value>, Refusal> {
    let Value::Object(end) = end else {
        return Err(Refusal::fault(text!(
            "the record ",
            END,
            " is of type ",
            python::type_name(end),
            ", which holds no tests"
        )));
    };
    let members = |key: &str| {
        let member = end
            .get(key)
            .ok_or_else(|| Refusal::fault(text!("the record ", END, " holds no ", key)))?;
        python::iterated(member).ok_or_else(|| {
            Refusal::fault(text!(
                "the ",
                key,
                " of the record ",
                END,
                " are of type ",
                python::type_name(member),
                ", which gives no members"
            ))
        })
    };
    let mut cases = members("tests")?.into_owned();
    // The first member of a nonempty text or object is a text, so such `controls` fault here before
    // any member is copied.
    if let Some(controls @ (Value::String(_) | Value::Object(_))) = end.get("controls")
        && python::truthy(controls)
    {
        return Err(no_test("str"));
    }
    for control in members("controls")?.iter() {
        let Value::Object(control) = control else {
            return Err(no_test(python::type_name(control)));
        };
        let test = control.get("test").ok_or_else(|| {
            Refusal::fault(text!("a control of the record ", END, " holds no test"))
        })?;
        cases.push(test.clone());
    }
    Ok(cases)
}

fn no_test(kind: &str) -> Refusal {
    Refusal::fault(text!(
        "a control of the record ",
        END,
        " is of type ",
        kind,
        ", which holds no test"
    ))
}

#[cfg(test)]
#[path = "committed_tests.rs"]
mod tests;
