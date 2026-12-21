//! Cases of the seeds. The lines are joined here from short pieces, so this file holds no
//! reference.

use regex::bytes::Regex;

use super::{Lines, stretches};

/// The seeds as one pattern over the bytes of a line, which the pattern engine reads apart from
/// the pass under test.
const SEEDS: &str =
    r"(?i-u)#[0-9]|issue|pull|prs?\b|ticket|merge request|blotter|github\.com|reports?\s*$";

/// What a made line is joined from: each seed's word in more than one case, the same words one
/// byte short or with another byte inside, and the bytes that stand around a seed.
const PIECES: [&str; 50] = [
    "#",
    "1",
    "9",
    "a",
    "_",
    " ",
    "\t",
    ".",
    ",",
    "issue",
    "ISSUE",
    "Issu",
    "ssue",
    "pull",
    "PuLL",
    "pul",
    "pr",
    "PR",
    "Prs",
    "prS",
    "p",
    "r",
    "s",
    "ticket",
    "TICKET",
    "ticke",
    "merge request",
    "Merge Request",
    "merge  request",
    "merge",
    "request",
    "blotter",
    "BLOTTER",
    "blotte",
    "github.com",
    "GitHub.Com",
    "github,com",
    "githubxcom",
    "report",
    "Reports",
    "REPORT",
    "reportx",
    "\r",
    "\u{e9}",
    "\u{17f}",
    "\u{b}",
    "u",
    "k",
    "b",
    "q",
];

/// A fixed sequence of numbers, so a failing text is the same in every run.
struct Sequence(u64);

impl Sequence {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).expect("31 bits") % bound
    }
}

fn text(sequence: &mut Sequence) -> Vec<u8> {
    let mut text = Vec::new();
    for line in 0..1 + sequence.below(6) {
        if line > 0 {
            text.push(b'\n');
        }
        for _ in 0..sequence.below(7) {
            text.extend_from_slice(PIECES[sequence.below(PIECES.len())].as_bytes());
        }
    }
    if sequence.below(3) == 0 {
        text.push(b'\n');
    }
    text
}

/// The pass over a file's bytes returns the lines the pattern engine matches against [`SEEDS`],
/// one line at a time and with a carriage return at a line's end cut, each under its number. A
/// pass that takes `pr` inside a word, that reads `report` in front of more text, that lets a
/// seed start in one line and end in the next, that misses a seed at a line's first or last byte
/// or that loses count of the lines it skips returns other lines.
#[test]
fn the_seeded_lines_are_the_lines_the_seed_pattern_matches() {
    let pattern = Regex::new(SEEDS).expect("the pattern compiles");
    let mut sequence = Sequence(1);
    let mut matched = 0;
    for _ in 0..4000 {
        let text = text(&mut sequence);
        let expected: Vec<(usize, &[u8])> = text
            .split(|&byte| byte == b'\n')
            .enumerate()
            .filter(|(_, line)| pattern.is_match(line.strip_suffix(b"\r").unwrap_or(line)))
            .collect();
        let mut lines = Lines::new(&text);
        let seeded: Vec<(usize, &[u8])> = std::iter::from_fn(|| lines.seeded()).collect();
        assert_eq!(seeded, expected, "{:?}", String::from_utf8_lossy(&text));
        matched += expected.len();
    }
    assert!(matched > 4000, "{matched} lines hold a seed");
}

/// `line` returns the line behind the last one returned, seeded or not, and the lines of a file
/// that ends in a line feed end in an empty line.
#[test]
fn a_line_is_read_behind_a_seeded_line_whatever_it_holds() {
    let text = ["none", "a pull", "none", "none", ""].join("\n");
    let mut lines = Lines::new(text.as_bytes());
    assert_eq!(lines.seeded(), Some((1, &b"a pull"[..])));
    assert_eq!(lines.line(), Some((2, &b"none"[..])));
    assert_eq!(lines.line(), Some((3, &b"none"[..])));
    assert_eq!(lines.line(), Some((4, &b""[..])));
    assert_eq!(lines.line(), None);
    assert_eq!(lines.seeded(), None);
    let mut lines = Lines::new(b"none\nnone");
    assert_eq!(lines.seeded(), None);
    assert_eq!(lines.line(), None);
}

/// Where the stretches of `line` start and end.
fn spans(line: &str) -> Vec<(usize, usize)> {
    stretches(line)
        .into_iter()
        .map(|stretch| (stretch.start, stretch.end))
        .collect()
}

/// A stretch runs between two bytes that no pattern reads, with both, and is returned where it
/// holds a seed or a character outside ASCII; two that share such a byte are returned as one.
/// The offsets below are counted by hand.
#[test]
fn a_stretch_is_cut_at_the_bytes_no_pattern_reads_and_kept_for_its_seed() {
    let sign = '#';
    assert_eq!(spans(&format!("ab,cd {sign}1,ef")), [(2, 9)]);
    assert_eq!(spans(&format!("ab,cd {sign}x,ef")), []);
    assert_eq!(spans("(a pull)"), [(0, 8)]);
    assert_eq!(spans("f(x); a pull; g(y)"), [(4, 13)]);
    assert_eq!(spans("a ticket"), [(0, 8)]);
    assert_eq!(spans("\u{e9},x"), [(0, 3)]);
    assert_eq!(spans("x;y\u{17f}"), [(1, 5)]);
    assert_eq!(spans("press, spread; prs_x"), []);
    assert_eq!(spans("press, a pr; prs x"), [(5, 18)]);
    assert_eq!(spans("a pr; x; prs x"), [(0, 5), (7, 14)]);
    assert_eq!(spans(""), []);
}
