const ERROR: &str = "ERROR: ";

const RUNTIMES: [&str; 14] = [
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

const STANDARD: [&str; 3] = ["core", "alloc", "std"];

fn last(output: &str) -> Option<(&str, std::str::Lines<'_>)> {
    let mut lines = output.lines();
    let mut found = None;
    while let Some(line) = lines.next() {
        if let Some((_, stated)) = line.split_once(ERROR) {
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

/// In `frame`, ` /` introduces a source position and ` (` introduces a
/// module. A trailing `+0x<hex>` is an offset, `@` introduces a symbol
/// version, a trailing `::h<16 hex>` is a legacy hash and `[<hex>]`
/// behind a name is a crate disambiguator.
fn function(frame: &str) -> String {
    let cuts = [" /", " ("].iter().filter_map(|cut| frame.find(cut));
    let name = &frame[..cuts.min().unwrap_or(frame.len())];
    let name = unmarked(name, "+0x", None);
    let name = name.split_once('@').map_or(name, |(name, _)| name);
    let mut rest = unmarked(name, "::h", Some(16));
    let mut plain = String::with_capacity(rest.len());
    while let Some((head, tail)) = rest.split_once('[') {
        plain.push_str(head);
        let hash = tail.split_once(']').filter(|(hash, _)| {
            !hash.is_empty()
                && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                && plain.ends_with(named)
        });
        rest = match hash {
            Some((_, behind)) => behind,
            None => {
                plain.push('[');
                tail
            }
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

fn passed(function: &str) -> bool {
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
        || bare.is_some() && (function.contains(ALLOCATOR) || standard())
}

pub(super) fn place(output: &str) -> Option<String> {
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
pub(super) fn error_type(output: &str) -> Option<String> {
    let (stated, _) = last(output)?;
    let words = stated.split_whitespace().take_while(|word| {
        !["on", "after", "at"].contains(word)
            && !word.contains(|digit: char| digit.is_ascii_digit())
    });
    let named = words.collect::<Vec<_>>().join(" ");
    (!named.is_empty()).then_some(named)
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
