//! The summaries of the checker lanes: the RC11 litmus oracle, GenMC, Kani, Verus, TLC and
//! Quint. Each reads the judge's `report.json` and prints a credited heading with the judged
//! cases only where no failure stands and the report says `credited`.

use super::report::{Summary, at, line, red};
use super::values::{Number, holds, item, members_of, shown, sorted_items, sum};
use crate::json::Value;
use crate::python::{self, equal, truthy, type_name};
use crate::text::{Text, text};
use crate::tools::json_field::document::{Stop, get, join, members, parse};

/// Prints the lines of a credited report's cases.
type Cases = fn(&Summary<'_>, &Value, &mut String) -> Result<(), Stop>;

/// Prints the summary of a checker lane and returns `true`, or returns `false` for another
/// lane.
///
/// # Errors
///
/// `summarized` refuses, behind the lines it printed, a report of another form than the lane's
/// lines read.
pub(super) fn summarized(summary: &Summary<'_>, out: &mut String) -> Result<bool, Stop> {
    let lane = summary.lane.to_str().unwrap_or_default();
    let module = &summary.module;
    let (title, cases): (Text, Cases) = match lane {
        "rc11" => (Text::from("RC11 litmus oracle"), rc11),
        "genmc" => (text!("GenMC ", module, " profile"), genmc),
        "kani" => (text!("Kani ", module, " profile"), kani),
        "verus" => (Text::from("Verus proofs"), verus),
        "tlc" => (text!("TLC ", module, " profile"), tlc),
        "quint" => (Text::from("Quint models"), quint),
        _ => return Ok(false),
    };
    let result = summary.load("report.json")?;
    if !summary.credited(result.as_ref())? {
        let reason = summary.reason(result.as_ref(), "the judgment did not run")?;
        line(out, &red(summary, &title, &text!("reason: ", reason)))?;
        return Ok(true);
    }
    let result = result.expect("a credited report was read");
    if lane == "quint" {
        // The Quint summary takes the report's cases ahead of its heading.
        members(&result, &["cases"])?;
    }
    line(out, &text!("### ", title, ": credited"))?;
    if lane == "tlc" {
        let credited = records(module);
        let revision = &summary.revision;
        line(
            out,
            &text!("- revision ", revision, "; this receipt credits ", credited),
        )?;
    } else {
        line(out, &text!("- revision ", summary.revision))?;
    }
    cases(summary, &result, out)?;
    summary.pins(out)?;
    Ok(true)
}

/// The records a profile's receipt credits.
fn records(module: &Text) -> &'static str {
    if *module == "scheduled" {
        "the pr and scheduled records"
    } else {
        "the pr records only"
    }
}

fn rc11(_: &Summary<'_>, result: &Value, out: &mut String) -> Result<(), Stop> {
    for (name, counts) in sorted_items(members(result, &["tests"])?, "the tests")? {
        let (outcome, positive) = (at(counts, "outcome")?, at(counts, "positive")?);
        let negative = at(counts, "negative")?;
        let counted = text!(" (", positive, " positive, ", negative, " negative)");
        line(out, &text!("- ", name, ": ", outcome, counted))?;
    }
    line(
        out,
        &Text::from(
            "- finite C11/RC11 litmus evidence for the inventoried encodings only; the Rust \
             translation, compiler and hardware obligations stay separate",
        ),
    )
}

fn genmc(summary: &Summary<'_>, result: &Value, out: &mut String) -> Result<(), Stop> {
    let (domain, credited) = if summary.module == "scheduled" {
        (
            "scheduled domain: the PR cases and two-reader grace",
            "the pr and scheduled records",
        )
    } else {
        (
            "PR domain: qualification cases, the credit cases and one-reader grace",
            "the pr records only",
        )
    };
    line(
        out,
        &text!("- ", domain, "; this receipt credits ", credited),
    )?;
    for (name, case) in sorted_items(members(result, &["cases"])?, "the cases")? {
        let place = if holds(case, "at")? {
            text!(" at ", at(case, "at")?)
        } else {
            Text::new()
        };
        let (verdict, executions) = (at(case, "result")?, at(case, "executions")?);
        let counted = text!(", ", executions, " complete executions");
        line(out, &text!("- ", name, ": ", verdict, place, counted))?;
    }
    let registry = summary.host.top.join("verification/genmc/expected.json");
    let declared = parse(
        &summary.source(&registry)?,
        "verification/genmc/expected.json",
    )?;
    let options = join(" ", members(&declared, &["options"])?, "the options")?;
    line(
        out,
        &text!(
            "- genmc ",
            options,
            ", no exploration bound or loop unrolling option; shims: genmc-std thread::spawn_f, \
             JoinHandle::join and __VERIFIER_assert_fail"
        ),
    )?;
    line(
        out,
        &Text::from(
            "- finite RC11 evidence for these standalone cases under GenMC's experimental Rust \
             frontend; the kernels include the production credit, grace and word modules by path \
             with a no-op probe, the production ERA_TERMINAL value, static memory, the thread \
             shims above and a transcription of the index and registration operations; no C++20 \
             or hardware equivalence is claimed",
        ),
    )
}

fn kani(summary: &Summary<'_>, result: &Value, out: &mut String) -> Result<(), Stop> {
    let scheduled = summary.module == "scheduled";
    let domain = if scheduled {
        "scheduled domain: every harness verification/kani/expected.json declares, at its stated \
         bounds; the declared gaps are checked by layout_tests and grant_tests"
    } else {
        "PR domain: the harnesses a manual dispatch runs"
    };
    line(
        out,
        &text!(
            "- ",
            domain,
            "; this receipt credits ",
            records(&summary.module)
        ),
    )?;
    let harnesses = members(result, &["harnesses"])?;
    let count = python::len(harnesses).ok_or_else(|| {
        Stop::refused(format!(
            "a {} of harnesses has no length",
            type_name(harnesses)
        ))
    })?;
    let listed = members_of(harnesses, "the harnesses")?;
    let total = |key: &'static str| -> Result<Number, Stop> {
        let mut counts = Vec::new();
        for (_, harness) in listed.iter() {
            counts.push(members(harness, &[key])?);
        }
        sum(counts)
    };
    let (checks, covers) = (total("checks")?, total("covers")?);
    let seconds = total("seconds")?.fixed(0)?;
    let (checks, covers) = (shown(Some(&checks.value())), shown(Some(&covers.value())));
    line(
        out,
        &text!(
            "- ",
            count,
            " harnesses, ",
            checks,
            " checks, ",
            covers,
            " covers satisfied, ",
            seconds,
            " s of verification"
        ),
    )?;
    let mut slowest = Vec::new();
    for (place, member) in listed.iter().enumerate() {
        let seconds = Number::of(members(&member.1, &["seconds"])?, "a harness's seconds")?;
        let unordered = matches!(seconds, Number::Real(real) if real.is_nan());
        slowest.push((unordered, seconds, place, member));
    }
    // A total order: numbers first, largest first, then `NaN`; ties keep the report's order.
    slowest.sort_by(|left, right| {
        left.0
            .cmp(&right.0)
            .then_with(|| {
                super::values::order(&right.1, &left.1).unwrap_or(std::cmp::Ordering::Equal)
            })
            .then(left.2.cmp(&right.2))
    });
    for (_, seconds, _, (name, counts)) in slowest.into_iter().take(10) {
        let (checks, covers) = (at(counts, "checks")?, at(counts, "covers")?);
        let took = seconds.fixed(1)?;
        line(
            out,
            &text!(
                "- ",
                name,
                ": ",
                checks,
                " checks, ",
                covers,
                " covers, ",
                took,
                " s"
            ),
        )?;
    }
    line(
        out,
        &Text::from(
            "- bit-precise bounded proofs of each harness's stated domain under Kani's default \
             checks; the reciprocal proof covers dividends below 2^24 and geometry_tests checks \
             the exactness bound for every span",
        ),
    )
}

fn verus(_: &Summary<'_>, result: &Value, out: &mut String) -> Result<(), Stop> {
    let verified = at(members(result, &["results"])?, "verified")?;
    let items = join(", ", members(result, &["results", "items"])?, "the items")?;
    line(out, &text!("- ", verified, " items verified; ", items))
}

fn tlc(_: &Summary<'_>, result: &Value, out: &mut String) -> Result<(), Stop> {
    for (name, case) in sorted_items(members(result, &["cases"])?, "the cases")? {
        let mode = if truthy(members(case, &["liveness"])?) {
            ", final liveness"
        } else {
            ""
        };
        let (distinct, seconds) = (at(case, "distinct")?, at(case, "seconds")?);
        line(
            out,
            &text!(
                "- ",
                name,
                ": ",
                distinct,
                " distinct states in ",
                seconds,
                " s",
                mode
            ),
        )?;
    }
    let unreached = get(result, "unreached")?;
    let models = match unreached {
        Some(unreached) => sorted_items(unreached, "the unreached spans")?,
        None => Vec::new(),
    };
    for (model, spans) in &models {
        match spans {
            Value::String(unread) => {
                line(
                    out,
                    &text!("- ", model, ": unreached spans unread: ", unread),
                )?;
            }
            Value::Array(spans) => {
                for span in spans {
                    let (section, place) = (at(span, "section")?, at(span, "at")?);
                    let quoted = text!(": `", at(span, "text")?, "`");
                    let named = text!("- ", model, ": unreached span of ", section);
                    line(out, &text!(named, " at ", place, quoted))?;
                }
            }
            _ => {}
        }
    }
    let empty = Value::Array(Vec::new());
    if !models.is_empty() && models.iter().all(|(_, spans)| equal(spans, &empty)) {
        let read = get(result, "unreached_read")?;
        let count = |key: &str| -> Result<Text, Stop> {
            Ok(shown(match read {
                Some(read) => get(read, key)?,
                None => None,
            }))
        };
        let (cases, lines) = (count("cases")?, count("span_lines")?);
        line(
            out,
            &text!(
                "- no listed span is unreached: ",
                cases,
                " cases and ",
                lines,
                " span lines read"
            ),
        )?;
    }
    line(
        out,
        &Text::from(
            "- finite instances at the bounds each configuration states; no refinement mapping \
             to the implementation",
        ),
    )
}

fn is(value: &Value, word: &str) -> bool {
    matches!(value, Value::String(text) if *text == word)
}

fn quint(_: &Summary<'_>, result: &Value, out: &mut String) -> Result<(), Stop> {
    for (name, case) in sorted_items(members(result, &["cases"])?, "the cases")? {
        if holds(case, "blocked")? {
            let blocked = at(case, "blocked")?;
            line(
                out,
                &text!("- ", name, ": withheld at ", blocked, "; no credit"),
            )?;
        }
        let command = members(case, &["command"])?;
        if is(command, "typecheck") {
            line(out, &text!("- ", name, ": the model typechecks"))?;
        } else if is(command, "replay") && !holds(case, "longest")? {
            let (traces, actions) = (at(case, "traces")?, at(case, "actions")?);
            let counted = text!(traces, " traces, ", actions, " actions");
            line(
                out,
                &text!(
                    "- ",
                    name,
                    ": core replay, ",
                    counted,
                    ", every decision matched"
                ),
            )?;
        } else if is(command, "replay") {
            let (traces, actions) = (at(case, "traces")?, at(case, "actions")?);
            let longest = at(case, "longest")?;
            line(
                out,
                &text!(
                    "- ",
                    name,
                    ": implementation replay, separate from the model results: ",
                    traces,
                    " Connect traces, ",
                    actions,
                    " actions, longest ",
                    longest,
                    ", every action reached, every projected state matched"
                ),
            )?;
        } else if holds(case, "traces")? {
            let lengths = members(case, &["lengths"])?;
            let traces = at(case, "traces")?;
            let (least, most) = (at(lengths, "min")?, at(lengths, "max")?);
            let witnessed = members(case, &["witnessed"])?;
            let seen = members_of(witnessed, "the witnesses")?
                .iter()
                .filter(|(_, hit)| truthy(hit))
                .count();
            let all = python::len(witnessed).expect("an object has a length");
            let spread = text!(traces, " traces of ", least, " to ", most, " states; ");
            line(
                out,
                &text!(
                    "- ",
                    name,
                    ": ",
                    spread,
                    seen,
                    " of ",
                    all,
                    " witnesses seen"
                ),
            )?;
        } else {
            let shape = if holds(case, "trace")? {
                text!("; counterexample of ", at(case, "trace")?, " states")
            } else {
                Text::new()
            };
            let lasso = if holds(case, "lasso")? {
                let lasso = members(case, &["lasso"])?;
                let (from, to) = (item(lasso, 0)?, item(lasso, 1)?);
                text!(", loop ", shown(Some(&from)), " to ", shown(Some(&to)))
            } else {
                Text::new()
            };
            let depth = match members(case, &["depth"])? {
                Value::Null => Text::new(),
                depth => text!(", depth ", shown(Some(depth))),
            };
            let (distinct, seconds) = (at(case, "distinct")?, at(case, "seconds")?);
            let states = text!(distinct, " distinct states", depth, shape, lasso);
            line(out, &text!("- ", name, ": ", states, ", ", seconds, " s"))?;
        }
    }
    line(
        out,
        &Text::from(
            "- model results: finite checks at the stated constants, whose guarantees cover this \
             model instance; the Connect replay reports implementation agreement over its \
             generated traces",
        ),
    )
}
