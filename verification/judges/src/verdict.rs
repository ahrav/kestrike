use std::str::Lines;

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
    }
}

pub fn first_error(err: &str) -> String {
    err.lines()
        .find(|line| line.starts_with("error"))
        .unwrap_or("no error line")
        .to_owned()
}

const RUNNING: &str = "     Running ";

const KILLED: &str = "` (signal: 9, SIGKILL: kill)";

const TAIL: [&str; 4] = ["successes:", "", "successes:", ""];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Totals {
    ok: bool,
    passed: u64,
    failed: u64,
    ignored: u64,
    measured: u64,
}

fn count(text: &str) -> Option<u64> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let canonical = digits && (text == "0" || !text.starts_with('0'));
    canonical.then(|| text.parse().ok()).flatten()
}

fn labeled<'a>(fields: &mut impl Iterator<Item = &'a str>, label: &str) -> Option<u64> {
    count(fields.next()?.strip_suffix(label)?.strip_suffix(' ')?)
}

fn totals(line: &str) -> Option<Totals> {
    let (word, rest) = line.strip_prefix("test result: ")?.split_once(". ")?;
    let ok = match word {
        "ok" => true,
        "FAILED" => false,
        _ => return None,
    };
    let mut fields = rest.split("; ");
    let passed = labeled(&mut fields, "passed")?;
    let failed = labeled(&mut fields, "failed")?;
    let ignored = labeled(&mut fields, "ignored")?;
    let measured = labeled(&mut fields, "measured")?;
    labeled(&mut fields, "filtered out")?;
    let time = fields
        .next()?
        .strip_prefix("finished in ")?
        .strip_suffix('s')?;
    let (whole, cents) = time.split_once('.')?;
    let timed = count(whole).is_some() && cents.len() == 2 && count(&format!("1{cents}")).is_some();
    let complete = timed && fields.next().is_none() && ok == (failed == 0);
    complete.then_some(Totals {
        ok,
        passed,
        failed,
        ignored,
        measured,
    })
}

fn running(line: &str) -> Option<u64> {
    match line.strip_prefix("running ")?.split_once(' ')? {
        (number, "test") => count(number).filter(|&tests| tests == 1),
        (number, "tests") => count(number).filter(|&tests| tests != 1),
        _ => None,
    }
}

enum Row<'a> {
    Ran(&'a str),
    Ignored(&'a str),
    Slow,
}

fn row<'a>(line: &'a str, path: &str) -> Option<Row<'a>> {
    let rest = line.strip_prefix("test ")?.strip_prefix(path)?;
    if let Some(notice) = rest.strip_prefix(" has been running for over ") {
        return count(notice.strip_suffix(" seconds")?).map(|_| Row::Slow);
    }
    let rest = rest.strip_prefix(" - should panic").unwrap_or(rest);
    match rest.strip_prefix(" ... ")? {
        word @ ("ok" | "FAILED") => Some(Row::Ran(word)),
        word if word == "ignored" || word.starts_with("ignored, ") => Some(Row::Ignored(word)),
        _ => None,
    }
}

#[derive(Default)]
struct Head<'a> {
    tests: u64,
    runs: u64,
    ran: Option<&'a str>,
    ignores: u64,
    ignored: Option<&'a str>,
    stray: Option<&'a str>,
    cut: bool,
}

fn head<'a>(lines: &mut Lines<'a>, path: &str, tests: u64) -> Head<'a> {
    let mut head = Head {
        tests,
        ..Head::default()
    };
    loop {
        let Some(line) = lines.next() else {
            head.cut = true;
            return head;
        };
        if line.is_empty() {
            return head;
        }
        match row(line, path) {
            Some(Row::Ran(word)) => {
                head.runs = head.runs.saturating_add(1);
                head.ran.get_or_insert(word);
            }
            Some(Row::Ignored(word)) => {
                head.ignores = head.ignores.saturating_add(1);
                head.ignored.get_or_insert(word);
            }
            Some(Row::Slow) => {}
            None => {
                head.stray.get_or_insert(line);
            }
        }
    }
}

fn inert(totals: Totals, tests: u64, ignores: u64) -> bool {
    let none = Totals {
        ok: true,
        passed: 0,
        failed: 0,
        ignored: ignores,
        measured: 0,
    };
    totals == none && tests == ignores
}

fn nonblank<'a>(next: impl FnMut() -> Option<&'a str>) -> Option<&'a str> {
    std::iter::from_fn(next).find(|line| !line.is_empty())
}

struct Front<'a> {
    inert: Vec<Option<&'a str>>,
    first: Option<Head<'a>>,
}

fn forward<'a>(lines: &mut Lines<'a>, path: &str) -> Result<Front<'a>, String> {
    let mut front = Front {
        inert: Vec::new(),
        first: None,
    };
    while let Some(line) = nonblank(|| lines.next()) {
        let outside = || format!("a line stands outside a test binary's block: {line}");
        let head = head(lines, path, running(line).ok_or_else(outside)?);
        if head.runs > 0 || head.stray.is_some() || head.cut {
            front.first = Some(head);
            return Ok(front);
        }
        let at = front.inert.len() + 1;
        let form = || format!("the block of test binary {at} is not libtest's form");
        if !TAIL.iter().all(|want| lines.next() == Some(*want)) {
            return Err(form());
        }
        let totals = lines.next().and_then(totals).ok_or_else(form)?;
        if !inert(totals, head.tests, head.ignores) {
            return Err(form());
        }
        front.inert.push(head.ignored);
    }
    Ok(front)
}

fn backward(lines: &mut Lines, path: &str) -> Result<(usize, Option<Totals>), String> {
    let mut after = 0;
    while let Some(line) = nonblank(|| lines.next_back()) {
        let Some(totals) = totals(line) else {
            if line.starts_with("test result: ") {
                return Err(format!("an unparsed result line: {line}"));
            }
            return Ok((after, None));
        };
        if totals.passed.saturating_add(totals.failed) > 0 {
            return Ok((after, Some(totals)));
        }
        let form =
            || format!("the block of test binary {after} from the end is not libtest's form");
        if !TAIL
            .iter()
            .rev()
            .all(|want| lines.next_back() == Some(*want))
            || lines.next_back() != Some("")
        {
            return Err(form());
        }
        let mut ignores: u64 = 0;
        let tests = loop {
            let line = lines.next_back().ok_or_else(form)?;
            if let Some(tests) = running(line) {
                break tests;
            }
            match row(line, path) {
                Some(Row::Ignored(_)) => ignores = ignores.saturating_add(1),
                _ => return Err(form()),
            }
        };
        if !inert(totals, tests, ignores) {
            return Err(form());
        }
        after += 1;
    }
    Ok((after, None))
}

fn stem_of(path: &str) -> Option<&str> {
    let file = path.rsplit('/').next()?;
    let (stem, hash) = file.rsplit_once('-')?;
    (hash.len() == 16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(stem)
}

fn launch(line: &str) -> Option<&str> {
    let (_, path) = line
        .strip_prefix(RUNNING)?
        .strip_suffix(')')?
        .rsplit_once(" (")?;
    stem_of(path).map(|_| path)
}

fn killed(line: &str) -> Option<&str> {
    let report = line.trim_start();
    let command = report
        .strip_prefix("process didn't exit successfully: `")?
        .strip_suffix(KILLED)?;
    command
        .split(' ')
        .next()
        .filter(|exe| !exe.starts_with('\''))
}

fn same(exe: &str, path: &str) -> bool {
    exe == path
        || exe
            .strip_suffix(path)
            .is_some_and(|front| front.ends_with('/'))
}

fn marker(line: &str) -> Option<&str> {
    let line = line.trim();
    (line.starts_with("not run:") || line.starts_with("skipped:")).then_some(line)
}

#[derive(Default)]
struct Launches<'a> {
    paths: Vec<&'a str>,
    mine: Option<usize>,
    marked: Option<&'a str>,
    stray: Option<&'a str>,
    killed: Vec<&'a str>,
}

fn launches<'a>(err: &'a str, stem: &str) -> Result<Launches<'a>, String> {
    let mut found = Launches::default();
    for line in err.lines() {
        if line.starts_with(RUNNING) {
            let path = launch(line)
                .ok_or_else(|| format!("a Running line outside cargo's form: {line}"))?;
            found.paths.push(path);
            continue;
        }
        found.killed.extend(killed(line));
        if let Some(marker) = marker(line) {
            let current = found.paths.last().and_then(|path| stem_of(path));
            let slot = if current == Some(stem) {
                &mut found.marked
            } else {
                &mut found.stray
            };
            slot.get_or_insert(marker);
        }
    }
    let named = |index: &usize| stem_of(found.paths[*index]) == Some(stem);
    let mine: Vec<usize> = (0..found.paths.len()).filter(named).collect();
    found.mine = match mine.as_slice() {
        [] => None,
        [one] => Some(*one),
        many => return Err(format!("{} test binaries named {stem} ran", many.len())),
    };
    Ok(found)
}

fn header(line: &str) -> Option<&str> {
    let (_, place) = line.strip_prefix("thread '")?.split_once(" panicked at ")?;
    place.strip_suffix(':')
}

const NOTES: [&str; 2] = [
    "test did not panic as expected",
    "panic did not contain expected string",
];

#[derive(Default)]
struct Payload<'a> {
    marker: Option<&'a str>,
    panics: usize,
    place: Option<&'a str>,
    message: Vec<&'a str>,
    note: Option<&'a str>,
}

fn payload<'a>(lines: impl Iterator<Item = &'a str>) -> Payload<'a> {
    let mut found = Payload::default();
    let mut message = false;
    for line in lines {
        if let Some(marker) = marker(line) {
            found.marker.get_or_insert(marker);
        }
        if let Some(place) = header(line) {
            found.panics += 1;
            message = found.panics == 1;
            found.place.get_or_insert(place);
            continue;
        }
        let note = line.strip_prefix("note: ");
        if let Some(note) = note.filter(|note| NOTES.iter().any(|form| note.starts_with(form))) {
            found.note.get_or_insert(note);
        }
        if message && (line.is_empty() || note.is_some()) {
            message = false;
        } else if message {
            found.message.push(line.trim());
        }
    }
    found
}

impl Payload<'_> {
    fn cause(&self) -> String {
        if let Some(note) = self.note {
            return note.to_owned();
        }
        match (self.panics, self.place) {
            (1, Some(place)) => {
                let place = match place.strip_prefix('/') {
                    Some(absolute) => absolute.rsplit('/').next().unwrap_or(absolute),
                    None => place,
                };
                format!("panicked at {place}: {}", self.message.join(" "))
            }
            (0, _) => "no panic recorded".to_owned(),
            (panics, _) => format!("{panics} panics recorded, none named as the cause"),
        }
    }
}

struct Block<'a> {
    word: &'a str,
    payload: Payload<'a>,
}

fn anchored<'a>(
    lines: &mut Lines<'a>,
    head: &Head<'a>,
    totals: Option<Totals>,
    path: &str,
    name: &str,
) -> Result<Block<'a>, String> {
    if head.cut || totals.is_none() {
        return Err(format!("the test binary {name} ended before its result"));
    }
    if let Some(line) = head.stray {
        return Err(format!(
            "a line of the test binary {name}'s head is no row of {path}: {line}"
        ));
    }
    let (Some(word), 1, 1, 0) = (head.ran, head.tests, head.runs, head.ignores) else {
        let (tests, rows) = (head.tests, head.runs.saturating_add(head.ignores));
        return Err(format!(
            "the test binary {name} announced {tests} tests and printed {rows} rows of {path}"
        ));
    };
    let ok = word == "ok";
    let want = Totals {
        ok,
        passed: u64::from(ok),
        failed: u64::from(!ok),
        ignored: 0,
        measured: 0,
    };
    if totals != Some(want) {
        return Err(format!(
            "the result of the test binary {name} disagrees with test {path} ... {word}"
        ));
    }
    let (opening, closing): (&[&str], &str) = if ok {
        (&["successes:"], "successes:")
    } else {
        (
            &["successes:", "", "successes:", "", "failures:"],
            "failures:",
        )
    };
    let named = format!("    {path}");
    let opened = opening.iter().all(|want| lines.next() == Some(*want));
    let trailer = [
        lines.next_back(),
        lines.next_back(),
        lines.next_back(),
        lines.next_back(),
    ];
    let closed = trailer == [Some(""), Some(named.as_str()), Some(closing), Some("")];
    let banner = format!("---- {path} stdout ----");
    let captured = match (lines.next(), lines.next()) {
        (None, _) => true,
        (Some(""), Some(line)) => line == banner,
        _ => false,
    };
    if !(opened && closed && captured) {
        return Err(format!(
            "the block of the test binary {name} is not libtest's form"
        ));
    }
    Ok(Block {
        word,
        payload: payload(lines),
    })
}

fn exited(code: i32, err: &str) -> Verdict {
    refuse(format!("the run exited {code}: {}", first_error(err)))
}

fn decide(out: &str, err: &str, code: i32, stem: &str, path: &str) -> Result<Verdict, String> {
    let mismatch = |why: String| Verdict::new(Outcome::Mismatch, why);
    let ran = launches(err, stem)?;
    let total = ran.paths.len();
    let name = |index: usize| stem_of(ran.paths[index]).unwrap_or_default();
    let absent = || mismatch(format!("unmet witness: no test binary {stem} ran {path}"));
    let beside = |index: usize| match ran.mine {
        None if code == 0 => absent(),
        _ => mismatch(format!(
            "the test binary {} ran test {path} beside {stem}",
            name(index)
        )),
    };
    let blocks = |count: usize| format!("{total} Running lines for {count} test binaries");
    let mut lines = out.lines();
    let front = forward(&mut lines, path)?;
    let before = front.inert.len();
    if let Some(mine) = ran.mine {
        let killed = ran.killed.iter().any(|exe| same(exe, ran.paths[mine]));
        if code == 101 && killed && mine + 1 == total && before >= mine {
            let detail = format!("the test binary {stem} was ended by a SIGKILL (137)");
            return Ok(Verdict::new(Outcome::Incomplete, detail));
        }
    }
    let Some(first) = front.first else {
        if before != total {
            return Err(blocks(before));
        }
        if code != 0 {
            return Ok(exited(code, err));
        }
        return Ok(match ran.mine.map(|mine| front.inert[mine]) {
            None => absent(),
            Some(Some(ignored)) => mismatch(format!("unmet witness: test {path} ... {ignored}")),
            Some(None) => mismatch(format!(
                "unmet witness: {stem} ran no test {path}, 0 passed"
            )),
        });
    };
    if first.cut && total != before + 1 {
        return Err(blocks(before + 1));
    }
    let (after, last) = backward(&mut lines, path)?;
    if before + after + 1 > total {
        return Err(blocks(before + after + 1));
    }
    let (at, end) = (before, total - 1 - after);
    if at < end {
        if first.runs > 0 && first.stray.is_none() && Some(at) != ran.mine {
            return Ok(beside(at));
        }
        if last.is_some() && Some(end) != ran.mine {
            return Ok(beside(end));
        }
        return Err(format!(
            "the test binaries {} and {} both ran a test",
            name(at),
            name(end)
        ));
    }
    let block = anchored(&mut lines, &first, last, path, name(at))?;
    let word = block.word;
    if code != if word == "ok" { 0 } else { 101 } {
        return Err(format!(
            "test {path} ... {word} in {}, exit {code}",
            name(at)
        ));
    }
    if Some(at) != ran.mine {
        return Ok(beside(at));
    }
    if word == "FAILED" {
        return Ok(mismatch(format!(
            "test {path} ... FAILED: {}",
            block.payload.cause()
        )));
    }
    if let Some(line) = block.payload.marker.or(ran.marked) {
        return Ok(mismatch(format!(
            "unmet witness: test {path} printed {line}"
        )));
    }
    if let Some(line) = ran.stray {
        return Err(format!(
            "a skip line stands outside the run of {stem}: {line}"
        ));
    }
    let detail = format!("test {path} ... ok in {stem}: 1 passed; 0 failed");
    Ok(Verdict::new(Outcome::Credited, detail))
}

/// Decides test `path` of the test binary whose file stem is `stem` from a `--show-output` run:
/// `out` is libtest's standard output, `err` cargo's standard error and `code` cargo's exit.
pub fn libtest(out: &str, err: &str, code: i32, stem: &str, path: &str) -> Verdict {
    if code != 0 && code != 101 {
        return exited(code, err);
    }
    decide(out, err, code, stem, path)
        .unwrap_or_else(|why| refuse(format!("unparsed test output: {why}")))
}

#[cfg(test)]
#[path = "verdict_tests.rs"]
pub(crate) mod tests;
