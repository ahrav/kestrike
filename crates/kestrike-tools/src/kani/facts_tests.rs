//! The facts of the committed Kani declaration and its proof sources. Each fact is a function that
//! returns its faults as sentences: a case asserts that the committed files give none, and each
//! control changes one input and asserts the fault that change gives.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::{Declaration, EXPECTED, INVENTORY, VERUS, declaration};
use crate::classes::{WORD, compiled};
use crate::genmc::refusal::read_json;
use crate::json::{self, Integer, Object, Text, Value};
use crate::paths::tests::Scratch;
use crate::python::{iterated, str_of, truthy};

/// Every band family covers the chunk lengths `1..LIMIT`, each `u32` chunk length of 4 KiB units.
const LIMIT: u64 = 1 << 20;

const GAP_FAMILIES: [&str; 5] = [
    "handoff",
    "layout_total",
    "local_layout",
    "record_length",
    "windows",
];

const POPULATION: &str = "crates/kestrike/src/failover/standbys/population_kani.rs";

static ADMISSION: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\n    fn an_admission_into_{WORD}+\(\) \{{\n        let seen = Admission::any\(\)\.at_place::<(\d)>\((\d)\);"
    ))
});

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn committed() -> Declaration {
    declaration(&checkout()).expect("the committed declaration loads")
}

fn object<'v>(value: &'v Value, key: &str) -> &'v Object {
    match value {
        Value::Object(object) => match object.get(key) {
            Some(Value::Object(member)) => member,
            other => panic!("the member {key} is {other:?}, no object"),
        },
        _ => panic!("the document is no object"),
    }
}

fn count(value: &Value) -> u64 {
    match value {
        Value::Integer(integer) => integer
            .to_string()
            .parse()
            .expect("a declared length is a u64"),
        other => panic!("{other:?} is no integer"),
    }
}

/// `bands` maps each band harness name the raw declaration spells, `MODULE::FAMILY_units_LO_HI`, to
/// its family, its band, its module and its check function.
fn bands(expected: &Declaration) -> BTreeMap<String, (String, (u64, u64), String, String)> {
    let mut named = BTreeMap::new();
    for (family, spec) in object(&expected.declared, "families").iter() {
        let module = str_of(&member(spec, "module")).to_string();
        let check = str_of(&member(spec, "check")).to_string();
        for band in iterated(&member(spec, "bands"))
            .expect("the bands list")
            .iter()
        {
            let pair = iterated(band).expect("a band is a pair");
            let (lo, hi) = (count(&pair[0]), count(&pair[1]));
            named.insert(
                format!("{module}::{family}_units_{lo}_{hi}"),
                (family.to_string(), (lo, hi), module.clone(), check.clone()),
            );
        }
    }
    named
}

fn member(value: &Value, key: &str) -> Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .cloned()
            .unwrap_or_else(|| panic!("the member {key} stands")),
        _ => panic!("{value:?} is no object"),
    }
}

type Piece = ((u64, u64), Option<String>);

/// `tiling_faults` reads each band harness of `expected` as a band of its family, then lays each
/// family's gaps and bands out by their ends: the pieces start at 1, each starts where the one before
/// ended and spans at least one length, and the last ends at [`LIMIT`]. A gap of a family with no
/// closing item holds no power of two, since the bands prove each power of two.
fn tiling_faults(expected: &Declaration) -> Vec<String> {
    let mut faults = Vec::new();
    let singles = object(&expected.declared, "singles");
    let named = bands(expected);
    let mut pieces: BTreeMap<String, Vec<Piece>> = BTreeMap::new();
    for name in expected.harnesses.keys() {
        if singles.get(name).is_some() {
            continue;
        }
        match named.get(name) {
            Some((family, band, _, _)) => pieces
                .entry(family.clone())
                .or_default()
                .push((*band, Some(name.clone()))),
            None => faults.push(format!(
                "{name} is no single and ends in no ::<family>_units_<lo>_<hi> of a declared band"
            )),
        }
    }
    let declared: Vec<String> = object(&expected.declared, "families")
        .iter()
        .map(|(family, _)| family.to_string())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let banded: Vec<String> = pieces.keys().cloned().collect();
    if banded != declared {
        faults.push(format!(
            "the families with a band harness are {banded:?}, not the declared {declared:?}"
        ));
    }
    let gapped: Vec<&str> = expected
        .gaps
        .iter()
        .map(|(family, _)| family.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if gapped != GAP_FAMILIES {
        faults.push(format!(
            "the families with gaps are {gapped:?}, not {GAP_FAMILIES:?}"
        ));
    }
    for (family, gaps) in &expected.gaps {
        if let Some(spans) = pieces.get_mut(family) {
            spans.extend(gaps.iter().map(|(lo, hi)| ((count(lo), count(hi)), None)));
        }
    }
    for (family, mut spans) in pieces {
        spans.sort();
        let mut at = 1;
        for ((lo, hi), name) in spans {
            if lo != at {
                faults.push(format!(
                    "{family} leaves an undeclared gap or an overlap at {at}"
                ));
            }
            if lo >= hi {
                let piece = name.as_deref().unwrap_or("a gap");
                faults.push(format!("{family}'s {piece} spans {lo}..{hi}, no length"));
            }
            let open = expected.closures.get(&family).is_none_or(Vec::is_empty);
            if name.is_none() && open && (0..20).any(|k| (lo..hi).contains(&(1 << k))) {
                faults.push(format!(
                    "{family}'s gap {lo}..{hi} holds a power of two the bands prove"
                ));
            }
            at = hi;
        }
        if at != LIMIT {
            faults.push(format!(
                "{family} stops at {at}, short of every u32 chunk length"
            ));
        }
    }
    faults
}

/// `module_source` names the file under `crates/kestrike/src` that holds the `verification` module
/// `module`.
fn module_source(module: &str) -> String {
    let module = module.strip_suffix("::verification").unwrap_or(module);
    format!("crates/kestrike/src/{}.rs", module.replace("::", "/"))
}

/// `cover_faults` reads, under `top`, the source of each harness's module, which `sources` must
/// name, and counts the `kani::cover!(` calls in the body of its check function: the family's check
/// for a band harness, the last segment of the name for a single. A body runs from `fn NAME(` at
/// four spaces of indent to the first `}` line at the same indent.
fn cover_faults(top: &Path, expected: &Declaration) -> Vec<String> {
    let named = bands(expected);
    let mut faults = Vec::new();
    for (name, harness) in &expected.harnesses {
        let (module, function) = match named.get(name) {
            Some((_, _, module, check)) => (module.clone(), check.clone()),
            None => {
                let (module, function) = name.rsplit_once("::").expect("a harness has a path");
                (module.to_owned(), function.to_owned())
            }
        };
        let source = module_source(&module);
        if !expected.sources.contains(&Text::from(source.as_str())) {
            faults.push(format!("{name}: {source} is no declared source"));
            continue;
        }
        let text = fs::read_to_string(top.join(&source)).expect("a declared source reads");
        let body = compiled(&format!(
            r"(?s)\n    fn {}\(.*?\n    \}}\n",
            regex::escape(&function)
        ));
        let Some(found) = body.find(&text) else {
            faults.push(format!("{name}: no {function} in {module}"));
            continue;
        };
        let covers = found.as_str().matches("kani::cover!(").count();
        if Integer::from(covers) != harness.covers {
            faults.push(format!(
                "{name}: {function} holds {covers} covers, and the declaration {}",
                harness.covers
            ));
        }
    }
    faults
}

/// `admission_faults` reads the admission proofs of `source`. An admission into N entries has one
/// proof per place of the record's shard, 2N + 1 places, so the proofs into two and three entries
/// call `at_place::<2>` with 0 to 4 and `at_place::<3>` with 0 to 6, each once, and every
/// `.at_place::<` of `source` is the call of one of those proofs.
fn admission_faults(source: &str) -> Vec<String> {
    let mut called: Vec<(String, String)> = ADMISSION
        .captures_iter(source)
        .map(|found| (found[1].to_owned(), found[2].to_owned()))
        .collect();
    called.sort();
    let places: Vec<(String, String)> = (0..5)
        .map(|at| ("2".to_owned(), at.to_string()))
        .chain((0..7).map(|at| ("3".to_owned(), at.to_string())))
        .collect();
    let mut faults = Vec::new();
    if called != places {
        faults.push(format!(
            "the admission proofs call at_place at {called:?}, not each place once"
        ));
    }
    let calls = source.matches(".at_place::<").count();
    if calls != called.len() {
        faults.push(format!(
            "{} at_place calls stand outside a declared admission proof",
            calls - called.len().min(calls)
        ));
    }
    faults
}

/// `closure_faults` holds each family with gaps to at least one closing item, each an item of the
/// Verus declaration's `tests` in `verus` or `kani:FAMILY` of a family whose gaps are empty.
fn closure_faults(expected: &Declaration, verus: &Value) -> Vec<String> {
    let mut closing: BTreeSet<String> = iterated(&member(verus, "tests"))
        .expect("the Verus tests list")
        .iter()
        .map(|item| str_of(item).to_string())
        .collect();
    for (family, spec) in object(&expected.declared, "families").iter() {
        if !truthy(&member(spec, "gaps")) {
            closing.insert(format!("kani:{family}"));
        }
    }
    let mut faults = Vec::new();
    for (family, items) in &expected.closures {
        if items.is_empty() {
            faults.push(format!("{family} declares a gap no Verus item closes"));
        }
        for item in items.iter().filter(|item| !closing.contains(*item)) {
            faults.push(format!(
                "{family}'s gaps rest on {item}, which no Verus test and no gapless family names"
            ));
        }
    }
    faults
}

/// `planted` writes the committed declaration with `change` applied, and the committed Verus
/// declaration and inventory, under a fresh scratch top, and loads the declaration from there.
fn planted(change: impl FnOnce(&mut Object)) -> Declaration {
    let scratch = Scratch::new("kani-facts");
    let Value::Object(mut declared) = read_json(&checkout().join(EXPECTED)).expect("it reads")
    else {
        panic!("the declaration is an object");
    };
    change(&mut declared);
    for (path, value) in [
        (EXPECTED, Value::Object(declared)),
        (VERUS, read_json(&checkout().join(VERUS)).expect("it reads")),
        (
            INVENTORY,
            read_json(&checkout().join(INVENTORY)).expect("it reads"),
        ),
    ] {
        let file = scratch.0.join(path);
        fs::create_dir_all(file.parent().expect("a parent")).expect("the directory is made");
        fs::write(&file, json::line(&value)).expect("the file is written");
    }
    declaration(&scratch.0).expect("the planted declaration loads")
}

fn mutable<'v>(object: &'v mut Object, key: &str) -> &'v mut Value {
    object
        .get_mut(key)
        .unwrap_or_else(|| panic!("the member {key} stands"))
}

fn members(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

#[test]
fn each_family_of_chunk_length_bands_and_its_declared_gaps_tile_every_admitted_length() {
    let expected = committed();
    assert_eq!(tiling_faults(&expected), Vec::<String>::new());

    let named = bands(&expected);
    let (family, (lo, _)) = named
        .values()
        .filter(|(family, _, _, _)| family == "handoff")
        .map(|(family, band, _, _)| (family.clone(), *band))
        .find(|(_, (lo, _))| *lo > 1)
        .expect("handoff has a band past its first");
    let mut dropped = expected.clone();
    let name = named
        .iter()
        .find(|(_, (owner, band, _, _))| *owner == family && band.0 == lo)
        .map(|(name, _)| name.clone())
        .expect("the band's harness");
    dropped.harnesses.remove(&name);
    assert_eq!(
        tiling_faults(&dropped),
        [format!(
            "handoff leaves an undeclared gap or an overlap at {lo}"
        )]
    );

    let mut open = expected.clone();
    open.closures.insert("windows".to_owned(), Vec::new());
    assert_eq!(
        tiling_faults(&open),
        ["windows's gap 4..1048576 holds a power of two the bands prove"]
    );

    let mut short = expected.clone();
    let windows = short
        .gaps
        .iter_mut()
        .find(|(family, _)| family == "windows")
        .expect("windows declares gaps");
    windows.1.last_mut().expect("a gap").1 = Value::Integer(Integer::from(LIMIT - 1));
    assert_eq!(
        tiling_faults(&short),
        ["windows stops at 1048575, short of every u32 chunk length"]
    );

    let mut empty = expected.clone();
    empty.gaps[0].1.push((
        Value::Integer(Integer::from(LIMIT)),
        Value::Integer(Integer::from(LIMIT)),
    ));
    let family = empty.gaps[0].0.clone();
    assert_eq!(
        tiling_faults(&empty),
        [format!(
            "{family}'s a gap spans {LIMIT}..{LIMIT}, no length"
        )]
    );

    let mut unbanded = expected.clone();
    unbanded.harnesses.retain(|name, _| {
        named
            .get(name)
            .is_none_or(|(family, ..)| family != "constructor")
    });
    assert_eq!(
        tiling_faults(&unbanded),
        [
            "the families with a band harness are [\"chunks_tile\", \"handoff\", \"layout_total\", \"local_layout\", \"record_length\", \"windows\"], not the declared [\"chunks_tile\", \"constructor\", \"handoff\", \"layout_total\", \"local_layout\", \"record_length\", \"windows\"]"
        ]
    );

    let mut stray = expected.clone();
    let any = stray.harnesses.values().next().expect("a harness").clone();
    stray.harnesses.insert(
        "net::geometry::verification::stray_units_1_2".to_owned(),
        any,
    );
    assert_eq!(
        tiling_faults(&stray),
        [
            "net::geometry::verification::stray_units_1_2 is no single and ends in no ::<family>_units_<lo>_<hi> of a declared band"
        ]
    );

    let mut ungapped = expected.clone();
    ungapped.gaps.retain(|(family, _)| family != "handoff");
    let faults = tiling_faults(&ungapped);
    assert_eq!(
        faults.first().map(String::as_str),
        Some(
            "the families with gaps are [\"layout_total\", \"local_layout\", \"record_length\", \"windows\"], not [\"handoff\", \"layout_total\", \"local_layout\", \"record_length\", \"windows\"]"
        ),
        "{faults:?}"
    );
    assert!(
        faults.len() > 1
            && faults[1..]
                .iter()
                .all(|fault| fault.starts_with("handoff ")),
        "{faults:?}"
    );
}

#[test]
fn each_declared_cover_count_is_the_source_count_within_its_module() {
    let expected = committed();
    assert_eq!(cover_faults(&checkout(), &expected), Vec::<String>::new());

    let read = "storage::volume::read::verification::handoff_units_";
    let geometry = "net::geometry::verification::handoff_units_";
    let moved = planted(|declared| {
        let families = members(mutable(declared, "families"));
        members(mutable(families, "handoff")).insert(
            "module",
            Value::String(Text::from("net::geometry::verification")),
        );
        if let Some(Value::Object(pins)) = declared.get_mut("unreachable") {
            let kept: Vec<(Text, Value)> = pins
                .iter()
                .filter(|(name, _)| !name.to_string().contains("::handoff_units_"))
                .cloned()
                .collect();
            *pins = Object::new();
            for (name, count) in kept {
                pins.insert(name, count);
            }
        }
        if let Some(Value::Object(counts)) = declared.get_mut("checks") {
            let kept: Vec<(Text, Value)> = counts.iter().cloned().collect();
            *counts = Object::new();
            for (name, count) in kept {
                let name = name.to_string().replace(read, geometry);
                counts.insert(name.as_str(), count);
            }
        }
        let Value::Array(compared) = mutable(declared, "compared") else {
            panic!("the compared list");
        };
        for name in compared.iter_mut() {
            *name = Value::String(Text::from(
                str_of(name).to_string().replace(read, geometry).as_str(),
            ));
        }
    });
    let handoff: Vec<String> = moved
        .harnesses
        .keys()
        .filter(|name| name.starts_with(geometry))
        .map(|name| {
            format!(
                "{name}: no handed_off_chunks_lie_inside_the_command_buffer in net::geometry::verification"
            )
        })
        .collect();
    assert!(!handoff.is_empty());
    assert_eq!(cover_faults(&checkout(), &moved), handoff);

    let read_source = "crates/kestrike/src/storage/volume/read.rs";
    let unsourced = planted(|declared| {
        let Value::Array(sources) = mutable(declared, "sources") else {
            panic!("the sources list");
        };
        sources.retain(|source| str_of(source) != read_source);
    });
    let held: Vec<String> = unsourced
        .harnesses
        .keys()
        .filter(|name| name.starts_with("storage::volume::read::"))
        .map(|name| format!("{name}: {read_source} is no declared source"))
        .collect();
    assert!(!held.is_empty());
    assert_eq!(cover_faults(&checkout(), &unsourced), held);

    let mut miscounted = expected.clone();
    let (name, harness) = miscounted.harnesses.iter_mut().next().expect("a harness");
    let name = name.clone();
    let declared = harness.covers.clone();
    harness.covers = Integer::sum([&declared, &Integer::from(1u64)]).expect("a sum");
    let raised = harness.covers.clone();
    let faults = cover_faults(&checkout(), &miscounted);
    assert_eq!(faults.len(), 1, "{faults:?}");
    assert!(
        faults[0].starts_with(&format!("{name}: "))
            && faults[0].ends_with(&format!(
                " holds {declared} covers, and the declaration {raised}"
            )),
        "{faults:?}"
    );
}

#[test]
fn the_admission_proofs_cover_every_place_of_two_and_three_entries_once() {
    let source = fs::read_to_string(checkout().join(POPULATION)).expect("the proofs read");
    assert_eq!(admission_faults(&source), Vec::<String>::new());

    let repeated = source.replacen("at_place::<3>(6)", "at_place::<3>(5)", 1);
    assert_ne!(repeated, source);
    assert_eq!(
        admission_faults(&repeated),
        [
            "the admission proofs call at_place at [(\"2\", \"0\"), (\"2\", \"1\"), (\"2\", \"2\"), (\"2\", \"3\"), (\"2\", \"4\"), (\"3\", \"0\"), (\"3\", \"1\"), (\"3\", \"2\"), (\"3\", \"3\"), (\"3\", \"4\"), (\"3\", \"5\"), (\"3\", \"5\")], not each place once"
        ]
    );

    let outside = format!("{source}\nfn more() {{ Admission::any().at_place::<2>(0); }}\n");
    assert_eq!(
        admission_faults(&outside),
        ["1 at_place calls stand outside a declared admission proof"]
    );
}

#[test]
fn every_declared_gap_rests_on_verified_verus_items_or_a_gapless_family() {
    let expected = committed();
    let verus = read_json(&checkout().join(VERUS)).expect("the Verus declaration reads");
    assert_eq!(closure_faults(&expected, &verus), Vec::<String>::new());
    assert_eq!(
        expected
            .closures
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        GAP_FAMILIES
    );

    let mut unclosed = expected.clone();
    unclosed.closures.insert("handoff".to_owned(), Vec::new());
    assert_eq!(
        closure_faults(&unclosed, &verus),
        ["handoff declares a gap no Verus item closes"]
    );

    for item in ["proof::absent", "kani:windows"] {
        let mut unverified = expected.clone();
        unverified
            .closures
            .insert("handoff".to_owned(), vec![item.to_owned()]);
        assert_eq!(
            closure_faults(&unverified, &verus),
            [format!(
                "handoff's gaps rest on {item}, which no Verus test and no gapless family names"
            )]
        );
    }

    let mut gapless = expected.clone();
    gapless
        .closures
        .insert("handoff".to_owned(), vec!["kani:constructor".to_owned()]);
    assert_eq!(closure_faults(&gapless, &verus), Vec::<String>::new());
}
