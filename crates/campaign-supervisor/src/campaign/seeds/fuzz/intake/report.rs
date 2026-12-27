use std::collections::BTreeMap;

const ERROR: &str = "ERROR: ";

const WRITTEN: &str = "Test unit written to ";

const TIMED_OUT: &str = "libFuzzer: timeout";

const RUNTIMES: [&str; 15] = [
    "__sanitizer",
    "__asan",
    "__lsan",
    "__ubsan",
    "__interceptor",
    "__interception",
    "MemcmpInterceptorCommon(",
    "fuzzer::",
    "libfuzzer_sys::",
    "core::",
    "alloc::",
    "std::",
    "hashbrown::",
    "rust_panic",
    "__rust",
];

const PASSED: [&str; 24] = [
    "abort",
    "raise",
    "gsignal",
    "pthread_kill",
    "__pthread_kill_implementation",
    "__restore_rt",
    "__kernel_rt_sigreturn",
    "_sigtramp",
    "exit",
    "_exit",
    "__run_exit_handlers",
    "LLVMFuzzerTestOneInput",
    "rust_fuzzer_test_input",
    "main",
    "__libc_start_main",
    "__libc_start_call_main",
    "_start",
    "malloc",
    "calloc",
    "realloc",
    "free",
    "posix_memalign",
    "memcmp",
    "bcmp",
];

const ALLOCATOR: &str = " as core::alloc::global::GlobalAlloc>::";

const STANDARD: [&str; 4] = ["core", "alloc", "std", "hashbrown"];

fn stated(line: &str) -> Option<&str> {
    let marked = line.strip_prefix("==").and_then(|process| {
        let behind = process.trim_start_matches(|digit: char| digit.is_ascii_digit());
        let numbered = behind.len() < process.len();
        behind.strip_prefix("==").filter(|_| numbered)
    });
    marked.map_or(line, str::trim_start).strip_prefix(ERROR)
}

fn last(output: &str) -> Option<(&str, std::str::Lines<'_>)> {
    let mut lines = output.lines();
    let mut found = None;
    while let Some(line) = lines.next() {
        if let Some(stated) = stated(line) {
            found = Some((stated, lines.clone()));
        }
    }
    found
}

fn frame(line: &str) -> Option<&str> {
    let numbered = line.trim_start().strip_prefix('#')?;
    let address = numbered.trim_start_matches(|digit: char| digit.is_ascii_digit());
    let hex = address.strip_prefix(" 0x")?;
    let named = hex.trim_start_matches(|digit: char| digit.is_ascii_hexdigit());
    (address.len() < numbered.len() && named.len() < hex.len()).then_some(named)
}

fn unmarked<'a>(name: &'a str, mark: &str, digits: Option<usize>) -> &'a str {
    match name.rsplit_once(mark) {
        Some((head, tail))
            if !tail.is_empty()
                && tail.bytes().all(|byte| byte.is_ascii_hexdigit())
                && digits.is_none_or(|digits| tail.len() == digits) =>
        {
            head
        }
        _ => name,
    }
}

fn named(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn unmoduled(frame: &str) -> &str {
    let built = frame.rsplit_once(" (BuildId: ").filter(|(_, id)| {
        let id = id.strip_suffix(')');
        id.is_some_and(|id| id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
    });
    let frame = built.map_or(frame, |(head, _)| head);
    let module = frame.rsplit_once(" (").filter(|(_, module)| {
        let offset = module.strip_suffix(')');
        let offset = offset.and_then(|module| module.rsplit_once("+0x"));
        offset.is_some_and(|(path, offset)| {
            !path.is_empty()
                && !offset.is_empty()
                && offset.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    });
    module.map_or(frame, |(head, _)| head)
}

/// In `frame`, ` /` introduces a source position, and a closing
/// ` (<module>+0x<hex>)`, optionally followed by ` (BuildId: <id>)`,
/// names the module. A trailing `+0x<hex>` is an offset, `@` introduces a symbol
/// version, a trailing `::h<16 hex>` is a legacy hash and `[<hex>]`
/// behind a name is a crate disambiguator.
fn function(frame: &str) -> String {
    let frame = unmoduled(frame);
    let relative = frame.rsplit_once(' ').and_then(|(name, word)| {
        let (path, number) = word.rsplit_once(':')?;
        let numbered = !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit());
        (numbered && !path.is_empty() && !path.ends_with(':')).then_some(name.len())
    });
    let cuts = frame.find(" /").into_iter().chain(relative);
    let name = &frame[..cuts.min().unwrap_or(frame.len())];
    let name = unmarked(name, "+0x", None);
    let name = name.split_once('@').map_or(name, |(name, _)| name);
    let mut rest = unmarked(name, "::h", Some(16));
    let mut plain = String::with_capacity(rest.len());
    while let Some((head, tail)) = rest.split_once('[') {
        plain.push_str(head);
        let digits = tail.bytes().take_while(u8::is_ascii_hexdigit).count();
        let hash = digits > 0 && tail[digits..].starts_with(']') && plain.ends_with(named);
        rest = if hash {
            &tail[digits + 1..]
        } else {
            plain.push('[');
            tail
        };
    }
    plain.push_str(rest);
    plain
}

/// A path's first identifier is its crate, as `core` is in
/// `<u8 as core::cmp::Eq>::eq`.
fn crates(function: &str) -> impl Iterator<Item = &str> {
    function.match_indices("::").filter_map(move |(at, _)| {
        let ahead = &function[..at];
        let start = ahead.rfind(|character| !named(character)).map_or(0, |end| {
            end + ahead[end..].chars().next().map_or(0, char::len_utf8)
        });
        let (before, name) = ahead.split_at(start);
        (!name.is_empty() && !before.ends_with("::")).then_some(name)
    })
}

/// The standard library alone defines the inherent methods of a raw pointer, a slice, an array and a
/// primitive type, which print by their receiver type, as `<*const u8>::read`, `<[u8]>::to_vec` and
/// `<usize>::pow`. `bare` is the function behind its opening `<`.
fn primitive(bare: &str) -> bool {
    let behind = bare.trim_start_matches(named);
    let word = behind.len() < bare.len() && behind.starts_with(">::");
    let composed = ["*const ", "*mut ", "["]
        .iter()
        .any(|start| bare.starts_with(start));
    (word || composed) && !qualified(bare)
}

fn qualified(bare: &str) -> bool {
    let (mut depth, mut arrow) = (0_usize, false);
    for (at, character) in bare.char_indices() {
        match character {
            '<' | '(' | '[' => depth += 1,
            '>' if arrow => {}
            '>' if depth == 0 => return false,
            '>' | ')' | ']' => depth = depth.saturating_sub(1),
            ' ' if depth == 0 && bare[at..].starts_with(" as ") => return true,
            _ => {}
        }
        arrow = character == '-';
    }
    false
}

fn returned(function: &str) -> &str {
    let mut name = function;
    while let Some((word, rest)) = name.split_once(' ') {
        if word.is_empty() || !word.chars().all(named) {
            break;
        }
        name = rest;
    }
    name
}

fn passed(function: &str) -> bool {
    let function = returned(function);
    let bare = function.strip_prefix('<');
    let standard = || {
        let mut crates = crates(function).peekable();
        crates.peek().is_some() && crates.all(|name| STANDARD.contains(&name))
    };
    function.is_empty()
        || RUNTIMES
            .iter()
            .any(|prefix| bare.unwrap_or(function).starts_with(prefix))
        || PASSED.contains(&function)
        || bare.is_some_and(|bare| function.contains(ALLOCATOR) || standard() || primitive(bare))
}

fn place(output: &str) -> Option<String> {
    let (_, lines) = last(output)?;
    lines
        .skip_while(|line| frame(line).is_none())
        .map_while(frame)
        .filter_map(|frame| frame.strip_prefix(" in "))
        .map(function)
        .find(|function| !passed(function))
}

/// An `ERROR: ` line names its error ahead of the word `on`, `after` or
/// `at` and ahead of its first address, count or time, as in
/// `AddressSanitizer: heap-buffer-overflow on address 0x...`.
fn error_type(output: &str) -> Option<String> {
    let (stated, _) = last(output)?;
    let words = stated.split_whitespace().take_while(|word| {
        !["on", "after", "at"].contains(word)
            && !word.contains(|digit: char| digit.is_ascii_digit())
    });
    let named = words.collect::<Vec<_>>().join(" ");
    (!named.is_empty()).then_some(named)
}

const AUDITED: &str = "fuzz: audited and tore down ";

const RETAINED: &str = " teardowns; retained ";

/// The worker prints `fuzz: audited and tore down TARGET: CLAIM; N
/// teardowns; retained KEPT` for a failure it judged. The first `: `
/// behind [`AUDITED`] ends the target, and the last
/// `; N teardowns; retained `, with N in decimal digits, ends the claim.
fn claim(line: &str) -> Option<&str> {
    let (_, judged) = line.strip_prefix(AUDITED)?.split_once(": ")?;
    let (judged, _) = judged.rsplit_once(RETAINED)?;
    let (claim, teardowns) = judged.rsplit_once("; ")?;
    let counted = !teardowns.is_empty() && teardowns.bytes().all(|byte| byte.is_ascii_digit());
    counted.then_some(claim)
}

fn reports<'a>(output: &'a str, mut found: impl FnMut(&'a str, std::ops::Range<usize>)) {
    let (mut report_awaiting_file, mut timeout_awaiting_report) = (None, None);
    let mut end = 0;
    for line in output.split_inclusive('\n') {
        if !line.ends_with('\n') {
            break;
        }
        let start = end;
        end += line.len();
        let written = line.split_once(WRITTEN);
        let file = written.and_then(|(_, path)| path.trim_end().rsplit('/').next());
        let header = stated(line);
        if file.is_none() && header.is_none() {
            continue;
        }
        if let Some((timeout, Some(report))) = timeout_awaiting_report {
            found(timeout, report..start);
            timeout_awaiting_report = None;
        }
        match file {
            Some(file) if file.starts_with("timeout-") => {
                report_awaiting_file = None;
                timeout_awaiting_report = Some((file, None));
            }
            Some(file) => {
                if let Some(report) = report_awaiting_file.take() {
                    found(file, report..start);
                }
                timeout_awaiting_report = None;
            }
            None => match timeout_awaiting_report {
                Some((timeout, _))
                    if header.is_some_and(|header| header.starts_with(TIMED_OUT)) =>
                {
                    timeout_awaiting_report = Some((timeout, Some(start)));
                }
                _ => {
                    timeout_awaiting_report = None;
                    report_awaiting_file = Some(start);
                }
            },
        }
    }
    if let Some((timeout, Some(report))) = timeout_awaiting_report {
        found(timeout, report..end);
    }
}

pub(super) fn paired(output: &str) -> BTreeMap<String, (String, String)> {
    let mut pairs = BTreeMap::new();
    reports(output, |file, report| {
        let report = &output[report];
        if let Some(named) = place(report).zip(error_type(report)) {
            pairs.entry(file.to_owned()).or_insert(named);
        }
    });
    pairs
}

/// `claimed` associates a claim with the report's input file when the
/// claim line and a `fuzz: ` counts line immediately precede the report,
/// in that order.
pub(super) fn claimed(output: &str) -> BTreeMap<String, String> {
    let mut claims = BTreeMap::new();
    reports(output, |file, report| {
        let mut ahead = output[..report.start].lines().rev();
        let counted = ahead.next().is_some_and(|line| line.starts_with("fuzz: "));
        if let Some(claim) = ahead.next().filter(|_| counted).and_then(claim) {
            claims
                .entry(file.to_owned())
                .or_insert_with(|| claim.to_owned());
        }
    });
    claims
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
