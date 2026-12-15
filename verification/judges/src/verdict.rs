use crate::phase::Status;
use crate::{Outcome, Verdict, refuse};

pub fn ended(name: &str, status: Status) -> Result<i32, Verdict> {
    let incomplete =
        |why: &str| Verdict::new(Outcome::Incomplete, format!("the {name} phase {why}"));
    match status {
        Status::Exited(code) => Ok(code),
        Status::Sent(124) => Err(incomplete("reached its deadline (124)")),
        Status::Sent(130) => Err(incomplete("was interrupted (130)")),
        Status::Sent(code) => Err(incomplete(&format!("was terminated ({code})"))),
        Status::Signaled(libc::SIGKILL) => Err(incomplete(
            "ended by a SIGKILL the judge did not send (137)",
        )),
        Status::Signaled(signal) => {
            let code = 128 + signal;
            Err(refuse(format!(
                "the {name} phase ended by signal {signal} the judge did not send ({code})"
            )))
        }
        Status::Unstarted => Err(refuse(format!("the {name} phase did not start"))),
        Status::Failed => Err(refuse(format!(
            "the {name} phase's streams or process group failed their checks after its end"
        ))),
    }
}

pub fn first_error(err: &str) -> String {
    err.lines()
        .find(|line| line.starts_with("error"))
        .unwrap_or("no error line")
        .to_owned()
}

struct Block<'a> {
    lines: Vec<&'a str>,
    result: Option<Totals>,
}

#[derive(Clone, Copy)]
struct Totals {
    ok: bool,
    passed: u64,
    failed: u64,
}

fn totals(line: &str) -> Option<Totals> {
    let rest = line.strip_prefix("test result: ")?;
    let (word, rest) = rest.split_once(". ")?;
    let ok = match word {
        "ok" => true,
        "FAILED" => false,
        _ => return None,
    };
    let mut fields = rest.split("; ");
    let mut count = |label: &str| -> Option<u64> {
        let field = fields.next()?;
        let number = field.strip_suffix(label)?.strip_suffix(' ')?;
        number.parse().ok()
    };
    let passed = count("passed")?;
    let failed = count("failed")?;
    Some(Totals { ok, passed, failed })
}

fn running(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("running ") else {
        return false;
    };
    let number = rest
        .strip_suffix(" tests")
        .or_else(|| rest.strip_suffix(" test"));
    number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn blocks(out: &str) -> Option<Vec<Block<'_>>> {
    let mut found: Vec<Block> = Vec::new();
    let mut open = false;
    for line in out.lines() {
        if running(line) {
            if open {
                return None;
            }
            found.push(Block {
                lines: Vec::new(),
                result: None,
            });
            open = true;
        } else if open {
            let block = found.last_mut()?;
            if line.starts_with("test result: ") {
                block.result = Some(totals(line)?);
                open = false;
            } else {
                block.lines.push(line);
            }
        } else if !line.trim().is_empty() {
            return None;
        }
    }
    Some(found)
}

fn binary(line: &str) -> Option<&str> {
    let rest = line.trim_start().strip_prefix("Running ")?;
    let (_, path) = rest.strip_suffix(')')?.rsplit_once(" (")?;
    let file = path.rsplit('/').next()?;
    let (stem, hash) = file.rsplit_once('-')?;
    (hash.len() == 16 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(stem)
}

fn panicked(lines: &[&str]) -> String {
    let Some(at) = lines.iter().position(|line| line.contains(" panicked at ")) else {
        return "no panicked at line".to_owned();
    };
    let (_, place) = lines[at].split_once(" panicked at ").unwrap_or_default();
    let place = place.strip_suffix(':').unwrap_or(place);
    let place = match place.strip_prefix('/') {
        Some(absolute) => absolute.rsplit('/').next().unwrap_or(absolute),
        None => place,
    };
    let message: Vec<&str> = lines[at + 1..]
        .iter()
        .take_while(|line| !line.is_empty() && !line.starts_with("note: "))
        .map(|line| line.trim())
        .collect();
    format!("panicked at {place}: {}", message.join(" "))
}

pub fn libtest(out: &str, err: &str, code: i32, stem: &str, path: &str) -> Verdict {
    let unparsed = |why: String| refuse(format!("unparsed test output: {why}"));
    let mismatch = |why: String| Verdict::new(Outcome::Mismatch, why);
    let exited = || refuse(format!("the run exited {code}: {}", first_error(err)));
    if code != 0 && code != 101 {
        return exited();
    }
    let ran: Vec<&str> = err.lines().filter_map(binary).collect();
    let Some(found) = blocks(out) else {
        return unparsed("a line stands outside a test binary's block".to_owned());
    };
    if ran.len() != found.len() {
        let (lines, blocks) = (ran.len(), found.len());
        return unparsed(format!("{lines} Running lines for {blocks} test binaries"));
    }
    let (mine, others): (Vec<_>, Vec<_>) = ran
        .into_iter()
        .zip(&found)
        .partition(|(name, _)| *name == stem);
    let block = match mine.as_slice() {
        [] if code == 0 => {
            return mismatch(format!("unmet witness: no test binary {stem} ran {path}"));
        }
        [] => return exited(),
        [(_, block)] => *block,
        _ => return unparsed(format!("{} test binaries named {stem} ran", mine.len())),
    };
    for (name, other) in others {
        match other.result {
            Some(totals) if totals.passed == 0 && totals.failed == 0 => {}
            Some(_) => return mismatch(format!("the test binary {name} ran a test beside {stem}")),
            None => return unparsed(format!("the test binary {name} printed no result")),
        }
    }
    let Some(totals) = block.result else {
        if err.contains("(signal: 9, SIGKILL: kill)") {
            let detail = format!("the test binary {stem} was ended by a SIGKILL (137)");
            return Verdict::new(Outcome::Incomplete, detail);
        }
        return unparsed(format!(
            "the test binary {stem} ended before its result, exit {code}"
        ));
    };
    let start = format!("test {path} ... ");
    let outcomes: Vec<&str> = block
        .lines
        .iter()
        .filter_map(|line| line.strip_prefix(&start))
        .collect();
    let none = totals.passed == 0 && totals.failed == 0;
    let not_run = block
        .lines
        .iter()
        .find(|line| line.trim_start().starts_with("not run:"));
    match (outcomes.as_slice(), not_run) {
        ([], _) if none && code == 0 => mismatch(format!(
            "unmet witness: {stem} ran no test {path}, 0 passed"
        )),
        (["ok"], Some(line)) if totals.ok && totals.passed == 1 && code == 0 => mismatch(format!(
            "unmet witness: test {path} printed {}",
            line.trim()
        )),
        (["ok"], None) if totals.ok && totals.passed == 1 && totals.failed == 0 && code == 0 => {
            let detail = format!("test {path} ... ok in {stem}: 1 passed; 0 failed");
            Verdict::new(Outcome::Credited, detail)
        }
        (["FAILED"], _) if !totals.ok && totals.failed == 1 && code == 101 => mismatch(format!(
            "test {path} ... FAILED: {}",
            panicked(&block.lines)
        )),
        ([ignored], _) if ignored.starts_with("ignored") && none && code == 0 => {
            mismatch(format!("unmet witness: test {path} ... {ignored}"))
        }
        _ => {
            let (count, passed, failed) = (outcomes.len(), totals.passed, totals.failed);
            unparsed(format!(
                "test {path}: {count} outcome lines, {passed} passed, {failed} failed, exit {code}"
            ))
        }
    }
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
pub(crate) mod tests;
