use super::exit::{Exit, Refusal, Rerun};
use crate::failover::report::Ended;
use crate::failover::restart::Check;
use crate::failover::retire::Target;
use crate::storage::store_tests::record;

/// Every kind of rerun, kept by hand: a new kind enters the list by its author's hand. The case below and the
/// gated owner's case of a rerun's code walk it.
pub(crate) const RERUNS: [Rerun; 12] = [
    Rerun::ControllerEvent,
    Rerun::Metadata,
    Rerun::PortClosed,
    Rerun::RecordedHolder,
    Rerun::Poisoned,
    Rerun::Unwound,
    Rerun::Takeover,
    Rerun::RoleChanged,
    Rerun::Records,
    Rerun::Unactivated,
    Rerun::Withdrawn,
    Rerun::Planned,
];

/// HOST-LOSS-KEEPS-VOLUME: a retirement request, a refusal and a retired volume park the process, so its supervisor
/// starts no new incarnation over them; every other kind, a rerun of any cause included, ends the process. The match
/// stops compiling when `Exit` gains a kind; the table checks that kind once a row names it.
#[test]
fn each_exit_kind_either_parks_or_ends_the_process() {
    let target = Target::of(&record());
    let table = [
        (Exit::Stopped, false),
        (Exit::Rerun(Rerun::ControllerEvent), false),
        (Exit::Held { recovery: target }, false),
        (Exit::Deposed, false),
        (Exit::Retire(target), true),
        (Exit::Refused(Refusal::Restart(Check::SuffixOnly)), true),
        (Exit::Retired, true),
        (Exit::Fault("unreadable configuration".to_owned()), false),
    ];
    for (exit, parks) in &table {
        match exit {
            Exit::Stopped
            | Exit::Rerun(_)
            | Exit::Held { .. }
            | Exit::Deposed
            | Exit::Retire(_)
            | Exit::Refused(_)
            | Exit::Retired
            | Exit::Fault(_) => {}
        }
        assert_eq!(exit.parks(), *parks, "{exit:?}");
    }
    for cause in RERUNS {
        assert!(!Exit::Rerun(cause).parks(), "{cause:?}");
    }
}

#[test]
fn every_kind_of_rerun_reports_the_one_label() {
    for cause in RERUNS {
        let label = match cause {
            Rerun::RoleChanged => Ended::RoleChanged,
            Rerun::Takeover => Ended::Takeover,
            _ => Ended::Rerun,
        };
        assert_eq!(Ended::from(&Exit::Rerun(cause)), label, "{cause:?}");
    }
}

const FAULT_PREFIXES: [&str; 2] = ["duties: ", "serve: "];

const FAULT_TEXTS: [&str; 2] = [super::duties::MISBOUND, super::serve::SINGLE_REACH_FOREIGN];

/// Each `QUOTE_SITES` tuple identifies a runbook, a section heading, and the fault text that section must quote.
const QUOTE_SITES: [(&str, &str, &str); 4] = [
    (
        "RB-blocker.md",
        "### Step 2: Read the owner's recovery fields",
        super::duties::MISBOUND,
    ),
    (
        "RB-blocker.md",
        "## A tenure withdrawn with no flip request and no hold",
        super::duties::MISBOUND,
    ),
    (
        "RB-blocker.md",
        "## A volume whose stored format this build refuses",
        super::serve::SINGLE_REACH_FOREIGN,
    ),
    (
        "RB-blocker.md",
        "### Step M1: Recognise the refusal",
        super::serve::SINGLE_REACH_FOREIGN,
    ),
];

const RUNBOOK_BOUND: u64 = 1 << 20;

const RUNBOOK_ENTRIES: usize = 256;

const RUNBOOKS_BOUND: u64 = 16 << 20;

#[test]
fn the_failover_runbooks_quote_the_duties_and_serve_fault_texts_as_the_code_writes_them() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/runbooks/failover");
    let runbooks = runbooks(&dir).unwrap_or_else(|error| panic!("{error}"));
    if let Err(error) = judged(&runbooks, &FAULT_TEXTS, &QUOTE_SITES) {
        panic!("{error}");
    }
}

/// `runbooks` pairs each `.md` filename with its UTF-8 contents. Errors identify the affected path.
fn runbooks(dir: &std::path::Path) -> Result<Vec<(String, String)>, String> {
    use std::io::Read as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let named = |path: &std::path::Path, error: &dyn std::fmt::Display| {
        format!("{}: {error}", path.display())
    };
    let status = std::fs::symlink_metadata(dir).map_err(|error| named(dir, &error))?;
    if !status.is_dir() {
        return Err(named(dir, &"no directory"));
    }
    let (mut found, mut listed, mut taken) = (Vec::new(), 0, 0_u64);
    for entry in std::fs::read_dir(dir).map_err(|error| named(dir, &error))? {
        let entry = entry.map_err(|error| named(dir, &error))?;
        listed += 1;
        if listed > RUNBOOK_ENTRIES {
            return Err(named(dir, &format!("over {RUNBOOK_ENTRIES} entries")));
        }
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "md") {
            continue;
        }
        let kind = entry.file_type().map_err(|error| named(&path, &error))?;
        if !kind.is_file() {
            return Err(named(&path, &"no regular file"));
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(&path)
            .map_err(|error| named(&path, &error))?;
        let opened = file.metadata().map_err(|error| named(&path, &error))?;
        if !opened.is_file() {
            return Err(named(&path, &"the opened entry is no regular file"));
        }
        let mut bytes = Vec::new();
        file.take(RUNBOOK_BOUND + 1)
            .read_to_end(&mut bytes)
            .map_err(|error| named(&path, &error))?;
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if size > RUNBOOK_BOUND {
            return Err(named(&path, &format!("over {RUNBOOK_BOUND} bytes")));
        }
        taken = taken.saturating_add(size);
        if taken > RUNBOOKS_BOUND {
            return Err(named(dir, &format!("runbooks over {RUNBOOKS_BOUND} bytes")));
        }
        let text = String::from_utf8(bytes).map_err(|error| named(&path, &error))?;
        found.push((entry.file_name().to_string_lossy().into_owned(), text));
    }
    found.sort();
    Ok(found)
}

/// `fence` returns a candidate fence's mark, run length, and trimmed suffix. The caller determines whether the
/// candidate closes the block.
fn fence(line: &str) -> Option<(char, usize, &str)> {
    let line = line.trim_start();
    let mark = line
        .chars()
        .next()
        .filter(|mark| matches!(mark, '`' | '~'))?;
    let rest = line.trim_start_matches(mark);
    let run = line.len() - rest.len();
    (run >= 3 && !(mark == '`' && rest.contains('`'))).then_some((mark, run, rest.trim()))
}

/// `prose` blanks each line of a fenced block, its fence lines included. A closing fence's trimmed line consists
/// solely of the opening mark repeated at least as many times as in the opening run.
fn prose(text: &str) -> Result<Vec<&str>, String> {
    let mut open: Option<(char, usize, usize)> = None;
    let mut lines = Vec::new();
    for (number, line) in (1_usize..).zip(text.lines()) {
        match (open, fence(line)) {
            (None, Some((mark, run, _))) => open = Some((mark, run, number)),
            (Some((mark, run, _)), Some((closing, length, "")))
                if closing == mark && length >= run =>
            {
                open = None;
            }
            (None, None) => {
                lines.push(line);
                continue;
            }
            (Some(_), _) => {}
        }
        lines.push("");
    }
    match open {
        Some((mark, run, number)) => {
            let marks = if mark == '`' { "backticks" } else { "tildes" };
            Err(format!(
                "line {number}: a fence of {run} {marks} stays open to the end"
            ))
        }
        None => Ok(lines),
    }
}

/// `code_spans` passes a trimmed `line`. A list item, table row, or heading starts a block; an open backtick run in
/// the preceding block causes an error.
fn opens_block(line: &str) -> bool {
    let ordered = line.trim_start_matches(|mark: char| mark.is_ascii_digit());
    let item = if ordered.len() < line.len() {
        ordered.strip_prefix(['.', ')'])
    } else {
        line.strip_prefix(['-', '*', '+'])
    };
    line.starts_with(['#', '|'])
        || item.is_some_and(|rest| rest.chars().next().is_none_or(char::is_whitespace))
}

/// Each span carries the index in `lines` of the line that opens it. A block ends at a blank line and ahead of each
/// line that `opens_block` accepts, and a heading or a table row is a block of one line. Within a block, a backtick
/// run opens a span that the next run of equal length closes, a backslash outside a span makes the character after
/// it plain text, and each line break inside a span reads as one space. A run that its block leaves unclosed is an
/// error that names the run's line, counted from 1.
fn code_spans(lines: &[&str]) -> Result<Vec<(usize, String)>, String> {
    let mut spans = Vec::new();
    let mut block: Vec<(usize, &str)> = Vec::new();
    for (index, line) in lines.iter().chain([&""]).enumerate() {
        let line = line.trim();
        let alone = (block.first()).is_some_and(|(_, opening)| opening.starts_with(['#', '|']));
        if !(line.is_empty() || alone || opens_block(line)) {
            block.push((index, line));
            continue;
        }
        let joined: Vec<&str> = block.iter().map(|&(_, line)| line).collect();
        let text = joined.join("\n");
        let run = |from: usize| text[from..].len() - text[from..].trim_start_matches('`').len();
        let mut at = 0;
        while let Some(start) = text[at..].find(['`', '\\']).map(|offset| at + offset) {
            let length = run(start);
            if length == 0 {
                at = start + 1 + text[start + 1..].chars().next().map_or(0, char::len_utf8);
                continue;
            }
            let opened = block[text[..start].matches('\n').count()].0;
            let mut close = start + length;
            loop {
                close += text[close..].find('`').ok_or_else(|| {
                    format!(
                        "line {}: a backtick run of length {length} has no closer of equal length",
                        opened + 1
                    )
                })?;
                if run(close) == length {
                    break;
                }
                close += run(close);
            }
            let content = text[start + length..close].replace('\n', " ");
            let stripped = content
                .strip_prefix(' ')
                .and_then(|inner| inner.strip_suffix(' '));
            let span = match stripped {
                Some(inner) if !inner.trim().is_empty() => inner.to_owned(),
                _ => content,
            };
            spans.push((opened, span));
            at = close + length;
        }
        block.clear();
        if !line.is_empty() {
            block.push((index, line));
        }
    }
    Ok(spans)
}

fn faults(lines: &[&str]) -> Result<Vec<(usize, String)>, String> {
    let mut spans = code_spans(lines)?;
    spans.retain(|(_, span)| FAULT_PREFIXES.iter().any(|prefix| span.starts_with(prefix)));
    Ok(spans)
}

/// `judged` requires each fault span of a runbook's prose to be one of `texts` and each of `texts` to be quoted in
/// some runbook's prose. Each entry in `sites` specifies the sole distinct fault text its runbook section must quote.
fn judged(
    runbooks: &[(String, String)],
    texts: &[&str],
    sites: &[(&str, &str, &str)],
) -> Result<(), String> {
    let mut read = Vec::new();
    let mut quoted = Vec::new();
    for (name, text) in runbooks {
        let lines = prose(text).map_err(|error| format!("{name}: {error}"))?;
        let found = faults(&lines).map_err(|error| format!("{name}: {error}"))?;
        for (_, span) in &found {
            if !texts.contains(&span.as_str()) {
                return Err(format!("{name}: `{span}` is no fault text of the code"));
            }
            quoted.push(span.clone());
        }
        read.push((name.as_str(), lines, found));
    }
    if let Some(text) = (texts.iter()).find(|text| !quoted.iter().any(|span| span == *text)) {
        return Err(format!("no failover runbook quotes `{text}`"));
    }
    for &(runbook, heading, text) in sites {
        let (_, lines, found) = (read.iter())
            .find(|(name, _, _)| *name == runbook)
            .ok_or_else(|| format!("no runbook {runbook}"))?;
        let start = (lines.iter())
            .position(|line| line.trim_end() == heading)
            .ok_or_else(|| format!("{runbook}: no heading `{heading}`"))?;
        let below = (lines[start + 1..].iter())
            .take_while(|line| !line.starts_with('#'))
            .count();
        let found: Vec<&str> = (found.iter())
            .filter(|(opened, _)| (start + 1..start + 1 + below).contains(opened))
            .map(|(_, span)| span.as_str())
            .collect();
        if found.is_empty() || found.iter().any(|span| *span != text) {
            return Err(format!(
                "{runbook}: the section `{heading}` quotes {found:?} where it quotes `{text}`"
            ));
        }
    }
    Ok(())
}

fn one(text: &str) -> Vec<(String, String)> {
    vec![("RB-control.md".to_owned(), text.to_owned())]
}

fn both() -> String {
    format!("`{}` and `{}`\n", FAULT_TEXTS[0], FAULT_TEXTS[1])
}

#[test]
fn a_stale_fault_text_behind_a_longer_fence_that_holds_a_shorter_run_is_read_as_prose() {
    let text = format!("{}\n````\n```\n````\n\n`duties: a stale text`\n", both());
    assert_eq!(
        judged(&one(&text), &FAULT_TEXTS, &[]),
        Err("RB-control.md: `duties: a stale text` is no fault text of the code".to_owned())
    );
    let closed = format!("{}\n~~~\n```\n~~~\n\n`serve: a stale text`\n", both());
    assert_eq!(
        judged(&one(&closed), &FAULT_TEXTS, &[]),
        Err("RB-control.md: `serve: a stale text` is no fault text of the code".to_owned())
    );
    let open = format!("{}\n````\n```\n", both());
    assert_eq!(
        judged(&one(&open), &FAULT_TEXTS, &[]),
        Err("RB-control.md: line 3: a fence of 4 backticks stays open to the end".to_owned())
    );
}

#[test]
fn a_fault_text_quoted_only_inside_a_fenced_example_reads_unquoted() {
    let [misbound, foreign] = FAULT_TEXTS;
    for fence in ["~~~", "```", "````"] {
        let text = format!("`{misbound}`\n\n{fence}\n`{foreign}`\n{fence}\n");
        assert_eq!(
            judged(&one(&text), &FAULT_TEXTS, &[]),
            Err(format!("no failover runbook quotes `{foreign}`")),
            "{fence}"
        );
        let moved = format!("`{misbound}`\n\n{fence}\nan example\n{fence}\n\n`{foreign}`\n");
        assert_eq!(judged(&one(&moved), &FAULT_TEXTS, &[]), Ok(()), "{fence}");
    }
}

#[test]
fn a_fault_text_wrapped_across_lines_reads_as_its_rendered_span() {
    let [misbound, foreign] = FAULT_TEXTS;
    let wrapped = |text: &str, at: usize| format!("{}\n  {}", &text[..at], &text[at + 1..]);
    for at in [
        misbound.find(' ').expect("a space"),
        misbound.rfind(' ').expect("a space"),
    ] {
        let text = format!("See `{}` and `{foreign}`.\n", wrapped(misbound, at));
        assert_eq!(
            judged(&one(&text), &FAULT_TEXTS, &[]),
            Ok(()),
            "wrapped at {at}"
        );
    }
    let changed = format!("{misbound} still");
    for at in [
        changed.find(' ').expect("a space"),
        changed.rfind(' ').expect("a space"),
    ] {
        let text = format!(
            "See `{}` and `{misbound}` and `{foreign}`.\n",
            wrapped(&changed, at)
        );
        assert_eq!(
            judged(&one(&text), &FAULT_TEXTS, &[]),
            Err(format!(
                "RB-control.md: `{changed}` is no fault text of the code"
            )),
            "wrapped at {at}"
        );
    }
    let spaced = misbound.replacen(' ', "  ", 2);
    let text = format!("`{spaced}` and `{misbound}` and `{foreign}`\n");
    assert_eq!(
        judged(&one(&text), &FAULT_TEXTS, &[]),
        Err(format!(
            "RB-control.md: `{spaced}` is no fault text of the code"
        ))
    );
}

#[test]
fn a_stale_fault_text_in_a_double_backtick_span_is_read() {
    let text = format!("{}\nand ``duties: a stale text`` beside it\n", both());
    assert_eq!(
        judged(&one(&text), &FAULT_TEXTS, &[]),
        Err("RB-control.md: `duties: a stale text` is no fault text of the code".to_owned())
    );
    let text = format!("``{}`` and ``{}``\n", FAULT_TEXTS[0], FAULT_TEXTS[1]);
    assert_eq!(judged(&one(&text), &FAULT_TEXTS, &[]), Ok(()));
}

#[test]
fn a_backtick_run_with_no_closer_in_its_block_is_refused_by_its_line() {
    let lone = |line: usize, length: usize| {
        format!(
            "RB-control.md: line {line}: a backtick run of length {length} has no closer of equal length"
        )
    };
    let stale = "RB-control.md: `duties: a stale text` is no fault text of the code".to_owned();
    let around = |marker: &str| {
        format!(
            "{marker} an item that holds a lone backtick `\n{marker} `duties: a stale text`\n\
             {marker} an item that holds a lone backtick `\n"
        )
    };
    let rows = [
        (
            "A paragraph that ends in a lone backtick `\n- `duties: a stale text`\n".to_owned(),
            lone(3, 1),
        ),
        (around("-"), lone(3, 1)),
        (around("*"), lone(3, 1)),
        (around("+"), lone(3, 1)),
        (around("1."), lone(3, 1)),
        (around("2)"), lone(3, 1)),
        (around("|"), lone(3, 1)),
        (
            "## A heading that holds a lone backtick `\nIt reads `duties: a stale text` above a lone backtick `\n"
                .to_owned(),
            lone(3, 1),
        ),
        (
            "| a row that holds a lone backtick ` |\nIt reads `duties: a stale text` above a lone backtick `\n"
                .to_owned(),
            lone(3, 1),
        ),
        (
            "A line that holds a lone backtick `\n## A heading reads `duties: a stale text` and a lone backtick `\n"
                .to_owned(),
            lone(3, 1),
        ),
        (
            "A line that holds a lone backtick `\n| `duties: a stale text` | a lone backtick ` |\n"
                .to_owned(),
            lone(3, 1),
        ),
        (
            "A paragraph whose second line\nholds a lone backtick `\n".to_owned(),
            lone(4, 1),
        ),
        (
            "A paragraph that holds `` and no second run of two\n".to_owned(),
            lone(3, 2),
        ),
        (
            "A paragraph.\n\n- `duties: a stale text`\n".to_owned(),
            stale,
        ),
    ];
    let read = |text: &str| judged(&one(&format!("{}\n{text}", both())), &FAULT_TEXTS, &[]);
    assert_eq!(
        (rows.iter().map(|(text, _)| (text, read(text)))).collect::<Vec<_>>(),
        (rows
            .iter()
            .map(|(text, refusal)| (text, Err(refusal.clone()))))
        .collect::<Vec<_>>()
    );
}

#[test]
fn a_stale_fault_text_between_two_escaped_backticks_is_read() {
    let text = format!(
        "{}\nAn escaped backtick \\` ahead of `duties: a stale text` and an escaped backtick \\` behind it.\n",
        both()
    );
    assert_eq!(
        judged(&one(&text), &FAULT_TEXTS, &[]),
        Err("RB-control.md: `duties: a stale text` is no fault text of the code".to_owned())
    );
    assert_eq!(
        judged(&one(&text.replace('\\', "")), &FAULT_TEXTS, &[]),
        Ok(()),
        "with no backslash each backtick pairs with one of the quote's, and the text between them is no span"
    );
}

#[test]
fn each_operator_site_quotes_its_own_fault_text() {
    let [misbound, foreign] = FAULT_TEXTS;
    let sites = [
        ("RB-control.md", "## Holder", misbound),
        ("RB-control.md", "## Format", foreign),
    ];
    let page = |holder: &str, format: &str| {
        format!(
            "# Control\n\n`{misbound}` and `{foreign}`\n\n## Holder\n\n{holder}\n\n## Format\n\n{format}\n"
        )
    };
    let good = page(&format!("read `{misbound}`"), &format!("read `{foreign}`"));
    assert_eq!(judged(&one(&good), &FAULT_TEXTS, &sites), Ok(()));
    let swapped = page(&format!("read `{misbound}`"), &format!("read `{misbound}`"));
    assert_eq!(
        judged(&one(&swapped), &FAULT_TEXTS, &sites),
        Err(format!(
            "RB-control.md: the section `## Format` quotes [\"{misbound}\"] where it quotes `{foreign}`"
        ))
    );
    let mistyped = page(
        &format!("read `{}`", &misbound[1..]),
        &format!("read `{foreign}`"),
    );
    assert_eq!(
        judged(&one(&mistyped), &FAULT_TEXTS, &sites),
        Err(format!(
            "RB-control.md: the section `## Holder` quotes [] where it quotes `{misbound}`"
        ))
    );
}

/// A directory of one case, removed with its entries when the case ends. This `Scratch` stays apart
/// from the tools crate's checked helper: that helper is test-build code of the tools crate, and this
/// crate has no dependency edge to it.
struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_runbook_reader_refuses_a_pipe_a_link_and_an_oversized_file_by_name() {
    let own = || {
        Scratch(crate::scratch::own_dir(
            &std::env::temp_dir(),
            "runbooks",
            0o700,
        ))
    };
    let pipe = own();
    let path = std::ffi::CString::new(pipe.0.join("pipe.md").into_os_string().into_encoded_bytes())
        .expect("premise: the path holds no NUL");
    // SAFETY: `path` is a NUL-terminated path that outlives the call.
    assert_eq!(
        unsafe { libc::mkfifo(path.as_ptr(), 0o600) },
        0,
        "premise: the pipe is made"
    );
    let refused = runbooks(&pipe.0).expect_err("a pipe is refused");
    assert!(refused.ends_with("pipe.md: no regular file"), "{refused}");
    let link = own();
    std::fs::write(link.0.join("target.txt"), both()).expect("premise: the target is written");
    std::os::unix::fs::symlink("target.txt", link.0.join("link.md"))
        .expect("premise: the link is made");
    let refused = runbooks(&link.0).expect_err("a link is refused");
    assert!(refused.ends_with("link.md: no regular file"), "{refused}");
    let large = own();
    let bytes = vec![b'a'; usize::try_from(RUNBOOK_BOUND).expect("the bound fits") + 1];
    std::fs::write(large.0.join("large.md"), bytes).expect("premise: the file is written");
    let refused = runbooks(&large.0).expect_err("an oversized file is refused");
    assert!(
        refused.ends_with(&format!("large.md: over {RUNBOOK_BOUND} bytes")),
        "{refused}"
    );
    let linked = own();
    std::os::unix::fs::symlink(&large.0, linked.0.join("dir")).expect("premise: the link is made");
    let refused = runbooks(&linked.0.join("dir")).expect_err("a linked directory is refused");
    assert!(refused.ends_with("dir: no directory"), "{refused}");
}
