use std::collections::VecDeque;
use std::str::Lines;

use crate::phase::Status;
use crate::{Outcome, Verdict, refuse};

pub fn ended(name: &str, status: Status) -> Result<i32, Verdict> {
    let incomplete =
        |why: &str| Verdict::new(Outcome::Incomplete, format!("the {name} phase {why}"));
    let unknown = || {
        refuse(format!(
            "the {name} phase recorded an end of no known form: {status:?}"
        ))
    };
    match status {
        Status::Exited(code @ 0..=255) => Ok(code),
        Status::Sent(124) => Err(incomplete("reached its deadline (124)")),
        Status::Sent(130) => Err(incomplete("was interrupted (130)")),
        Status::Sent(143) => Err(incomplete("was terminated (143)")),
        Status::Signaled(libc::SIGKILL) => Err(incomplete(
            "ended by a SIGKILL the judge did not send (137)",
        )),
        Status::Signaled(signal @ 1..=64) => {
            let code = 128 + signal;
            Err(refuse(format!(
                "the {name} phase ended by signal {signal} the judge did not send ({code})"
            )))
        }
        Status::Unstarted => Err(refuse(format!("the {name} phase did not start"))),
        Status::Exited(_) | Status::Sent(_) | Status::Signaled(_) => Err(unknown()),
    }
}

pub fn first_error(err: &str) -> String {
    err.lines()
        .find(|line| line.starts_with("error"))
        .unwrap_or("no error line")
        .to_owned()
}

const RUNNING: &str = "     Running ";

const REPORT: &str = "process didn't exit successfully: `";

const KILLED: &str = "` (signal: 9, SIGKILL: kill)";

const TAIL: [&str; 4] = ["successes:", "", "successes:", ""];

const QUOTED: usize = 16;

const WIDTH: usize = 256;

fn cut(line: &str) -> &str {
    let mut end = line.len().min(WIDTH);
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    &line[..end]
}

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
    Ran(&'a str, bool),
    Ignored(&'a str),
    Slow,
}

fn row<'a>(line: &'a str, path: &str) -> Option<Row<'a>> {
    let rest = line.strip_prefix("test ")?.strip_prefix(path)?;
    if let Some(notice) = rest.strip_prefix(" has been running for over ") {
        return count(notice.strip_suffix(" seconds")?).map(|_| Row::Slow);
    }
    let (rest, should) = match rest.strip_prefix(" - should panic") {
        Some(rest) => (rest, true),
        None => (rest, false),
    };
    match rest.strip_prefix(" ... ")? {
        word @ ("ok" | "FAILED") => Some(Row::Ran(word, should)),
        word if word == "ignored" || word.starts_with("ignored, ") => Some(Row::Ignored(word)),
        _ => None,
    }
}

#[derive(Default)]
struct Head<'a> {
    tests: u64,
    runs: u64,
    ran: Option<(&'a str, bool)>,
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
            Some(Row::Ran(word, should)) => {
                head.runs = head.runs.saturating_add(1);
                head.ran.get_or_insert((word, should));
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

fn names(command: &str, path: &str) -> bool {
    let Some(at) = command.find(path) else {
        return false;
    };
    let (before, after) = (&command[..at], &command[at + path.len()..]);
    let prefix = before.is_empty() || (!path.starts_with('/') && before.ends_with('/'));
    prefix && !before.contains(' ') && (after.is_empty() || after.starts_with(' '))
}

const REQUIRED: &str = "not run where KESTRIKE_REQUIRE_BODY requires the case's body:";

fn marker(line: &str) -> Option<&str> {
    let line = line.trim();
    let skip = line.starts_with("not run:")
        || line.starts_with("skipped:")
        || line.contains(": not run:")
        || line.contains(": skipped:")
        || line.contains(REQUIRED);
    skip.then_some(cut(line))
}

#[derive(Default)]
struct Launches<'a> {
    paths: Vec<&'a str>,
    mine: Option<usize>,
    marked: Option<&'a str>,
    stray: Option<&'a str>,
    report: Option<(usize, &'a str)>,
}

impl Launches<'_> {
    fn killed(&self, mine: usize) -> bool {
        let Some((after, command)) = self.report else {
            return false;
        };
        let last = after == self.paths.len() && mine + 1 == after;
        last && command
            .strip_suffix(KILLED)
            .is_some_and(|command| names(command, self.paths[mine]))
    }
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
        if let Some(command) = line.trim_start().strip_prefix(REPORT) {
            found.report = Some((found.paths.len(), command));
        }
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

/// `header` extracts `NAME` and `PLACE` from `thread 'NAME' panicked at PLACE:` and from the
/// form with a thread id, `thread 'NAME' (ID) panicked at PLACE:`.
fn header(line: &str) -> Option<(&str, &str)> {
    let (named, place) = line.strip_prefix("thread '")?.split_once(" panicked at ")?;
    let (name, _) = named.rsplit_once('\'')?;
    Some((name, place.strip_suffix(':')?))
}

const NOTES: [&str; 3] = [
    "test did not panic as expected",
    "panic did not contain expected string",
    "expected panic with string value",
];

#[derive(Clone)]
struct Panic<'a> {
    place: &'a str,
    message: Vec<&'a str>,
}

#[derive(Default)]
struct Payload<'a> {
    should: bool,
    marker: Option<&'a str>,
    panics: usize,
    first: Option<Panic<'a>>,
    own: Option<Panic<'a>>,
    owns: usize,
    open: Option<(bool, Panic<'a>)>,
    note: Option<&'a str>,
}

impl<'a> Payload<'a> {
    fn close(&mut self) {
        if let Some((own, panic)) = self.open.take() {
            if own {
                self.own = Some(panic.clone());
                self.owns = self.owns.saturating_add(1);
            }
            self.first.get_or_insert(panic);
        }
    }

    fn feed(&mut self, line: &'a str, path: &str) {
        if let Some(marker) = marker(line) {
            self.marker.get_or_insert(marker);
        }
        if let Some((name, place)) = header(line) {
            self.close();
            self.panics = self.panics.saturating_add(1);
            let panic = Panic {
                place,
                message: Vec::new(),
            };
            self.open = Some((name == path, panic));
            return;
        }
        let note = line.strip_prefix("note: ");
        let noted = note.filter(|note| NOTES.iter().any(|form| note.starts_with(form)));
        if let Some(noted) = noted.filter(|_| self.should) {
            self.note = Some(noted);
        }
        if line.is_empty() || note.is_some() {
            self.close();
        } else if let Some((_, panic)) = &mut self.open
            && panic.message.len() < QUOTED
        {
            panic.message.push(cut(line.trim()));
        }
    }

    /// Names a `#[should_panic]` test's note, else the last panic of the test's own thread,
    /// else a block's one panic.
    fn cause(&self) -> String {
        let quoted = |panic: &Panic| {
            let place = match panic.place.strip_prefix('/') {
                Some(absolute) => absolute.rsplit('/').next().unwrap_or(absolute),
                None => panic.place,
            };
            let last = match self.owns {
                0 | 1 => String::new(),
                owns => format!(" (the last of {owns} panics of the test's thread)"),
            };
            format!("panicked at {place}: {}{last}", panic.message.join(" "))
        };
        if let Some(note) = self.note {
            return match (&self.own, note.starts_with(NOTES[1])) {
                (Some(panic), true) => format!("{note}; the test's thread {}", quoted(panic)),
                _ => note.to_owned(),
            };
        }
        let one = (self.panics == 1).then_some(self.first.as_ref()).flatten();
        match (self.panics, self.own.as_ref().or(one)) {
            (0, _) => "no panic recorded".to_owned(),
            (_, Some(panic)) => quoted(panic),
            (panics, None) => {
                format!("{panics} panics recorded, none by the test's own thread")
            }
        }
    }
}

enum Block<'a> {
    Inert(Option<&'a str>),
    Ran { word: &'a str, payload: Payload<'a> },
}

/// `active` treats the first parseable `test result:` line immediately after `closed` as the
/// result for `path`. When stdout is present, `active` treats the lines between `banner` and
/// `closed` as the payload the test printed.
fn active<'a>(
    lines: &mut Lines<'a>,
    head: &Head<'a>,
    path: &str,
    at: usize,
) -> Result<Block<'a>, String> {
    if let Some(line) = head.stray {
        return Err(format!(
            "a line of the head of test binary {at} is no row of {path}: {line}"
        ));
    }
    let (Some((word, should)), 1, 1, 0) = (head.ran, head.tests, head.runs, head.ignores) else {
        let (tests, rows) = (head.tests, head.runs.saturating_add(head.ignores));
        return Err(format!(
            "the test binary {at} announced {tests} tests and printed {rows} rows of {path}"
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
    let (opening, closing): (&[&str], &str) = if ok {
        (&["successes:"], "successes:")
    } else {
        (
            &["successes:", "", "successes:", "", "failures:"],
            "failures:",
        )
    };
    let form = || format!("the block of test binary {at} is not libtest's form");
    if !opening.iter().all(|want| lines.next() == Some(*want)) {
        return Err(form());
    }
    let named = format!("    {path}");
    let banner = format!("---- {path} stdout ----");
    let closed = ["", closing, named.as_str(), ""];
    let mut held: VecDeque<&'a str> = VecDeque::with_capacity(closed.len() + 1);
    let mut payload = Payload {
        should,
        ..Payload::default()
    };
    let mut fed = 0usize;
    loop {
        let Some(line) = lines.next() else {
            return Err(format!("the test binary {at} ended before its result"));
        };
        if held.iter().eq(closed.iter())
            && let Some(totals) = totals(line)
        {
            if fed == 1 {
                return Err(form());
            }
            if totals != want {
                return Err(format!(
                    "the result of test binary {at} disagrees with test {path} ... {word}"
                ));
            }
            payload.close();
            return Ok(Block::Ran { word, payload });
        }
        held.push_back(line);
        if held.len() > closed.len() {
            let Some(gone) = held.pop_front() else {
                continue;
            };
            match fed {
                0 if gone.is_empty() => {}
                1 if gone == banner => {}
                0 | 1 => return Err(form()),
                _ => payload.feed(gone, path),
            }
            fed = fed.saturating_add(1);
        }
    }
}

fn blocks<'a>(out: &'a str, path: &str, limit: usize) -> Result<Vec<Block<'a>>, String> {
    let mut lines = out.lines();
    let mut found = Vec::new();
    while found.len() < limit {
        let Some(line) = nonblank(|| lines.next()) else {
            break;
        };
        let at = found.len() + 1;
        let outside = || format!("a line stands outside a test binary's block: {line}");
        let head = head(&mut lines, path, running(line).ok_or_else(outside)?);
        if head.cut {
            return Err(format!("the test binary {at} ended before its result"));
        }
        if head.runs > 0 || head.stray.is_some() {
            found.push(active(&mut lines, &head, path, at)?);
            continue;
        }
        let form = || format!("the block of test binary {at} is not libtest's form");
        if !TAIL.iter().all(|want| lines.next() == Some(*want)) {
            return Err(form());
        }
        let totals = lines.next().and_then(totals).ok_or_else(form)?;
        if !inert(totals, head.tests, head.ignores) {
            return Err(form());
        }
        found.push(Block::Inert(head.ignored));
    }
    Ok(found)
}

fn exited(code: i32, err: &str) -> Verdict {
    refuse(format!("the run exited {code}: {}", first_error(err)))
}

fn decide(out: &str, err: &str, code: i32, stem: &str, path: &str) -> Result<Verdict, String> {
    let mismatch = |why: String| Verdict::new(Outcome::Mismatch, why);
    let ran = launches(err, stem)?;
    let total = ran.paths.len();
    let name = |index: usize| stem_of(ran.paths[index]).unwrap_or_default();
    if let Some(mine) = ran.mine {
        let inert = |front: Vec<Block>| {
            front.len() == mine && front.iter().all(|block| matches!(block, Block::Inert(_)))
        };
        let failed = blocks(out, path, total.saturating_add(1)).is_ok_and(|found| {
            found.len() == total
                && matches!(found.get(mine), Some(Block::Ran { word: "FAILED", .. }))
        });
        if code == 101 && !failed && ran.killed(mine) && blocks(out, path, mine).is_ok_and(inert) {
            let detail = format!("the test binary {stem} was ended by a SIGKILL (137)");
            return Ok(Verdict::new(Outcome::Incomplete, detail));
        }
    }
    let found = blocks(out, path, total.saturating_add(1))?;
    if !out.is_empty() && !out.ends_with('\n') {
        return Err("libtest's output ends inside a line".to_owned());
    }
    if found.len() != total {
        let blocks = found.len();
        return Err(format!("{total} Running lines for {blocks} test binaries"));
    }
    let absent = || mismatch(format!("unmet witness: no test binary {stem} ran {path}"));
    let active: Vec<(usize, &str)> = (found.iter().enumerate())
        .filter_map(|(index, block)| match block {
            Block::Ran { word, .. } => Some((index, *word)),
            Block::Inert(_) => None,
        })
        .collect();
    let Some(&(last, word)) = active.last() else {
        if code != 0 {
            return Ok(exited(code, err));
        }
        return Ok(match ran.mine.map(|mine| &found[mine]) {
            None => absent(),
            Some(Block::Inert(Some(ignored))) => {
                mismatch(format!("unmet witness: test {path} ... {ignored}"))
            }
            Some(_) => mismatch(format!(
                "unmet witness: {stem} ran no test {path}, 0 passed"
            )),
        });
    };
    if let Some(&(earlier, _)) = active
        .iter()
        .find(|&&(index, word)| index != last && word != "ok")
    {
        return Err(format!(
            "the test binary {} failed test {path} ahead of a later run of it",
            name(earlier)
        ));
    }
    if code != if word == "ok" { 0 } else { 101 } {
        return Err(format!(
            "test {path} ... {word} in {}, exit {code}",
            name(last)
        ));
    }
    let named = active
        .iter()
        .filter(|&&(index, _)| Some(index) != ran.mine)
        .min_by_key(|&&(_, word)| word == "ok");
    if let Some(&(other, _)) = named {
        return Ok(match ran.mine {
            None if code == 0 => absent(),
            _ => mismatch(format!(
                "the test binary {} ran test {path} beside {stem}",
                name(other)
            )),
        });
    }
    let Block::Ran { payload, .. } = &found[last] else {
        return Err(format!(
            "the block of test binary {} ran no test",
            name(last)
        ));
    };
    if word == "FAILED" {
        return Ok(mismatch(format!(
            "test {path} ... FAILED: {}",
            payload.cause()
        )));
    }
    if let Some(line) = payload.marker.or(ran.marked) {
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

/// `libtest` returns a verdict for test `path` in the binary with file stem `stem` from a
/// `--show-output` run: `out` is libtest's standard output, `err` cargo's standard error and
/// `code` cargo's exit.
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
