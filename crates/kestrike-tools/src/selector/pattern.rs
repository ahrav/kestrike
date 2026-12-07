//! This module matches the test inventory's row patterns under `witnesses`, `bound` and `member`.
//! [`Pattern::compile`] accepts exactly the grammar below, and [`Pattern::search`] returns the match
//! at the leftmost matching position, with the span of group 1's last capture.
//!
//! The grammar: `^` as the pattern's first character; `$`; a literal, which is any character but
//! `\ ^ $ . [ ] ( ) { } | * + ?`; the escapes `\.`, `\[`, `\]`, `\{` and `\}` as literals and `\S`,
//! `\d` and `\w` as classes; `.`; a bracket class of single characters and ranges `a-b`, with `-` as
//! its last item a literal; a capturing group `(...)`, a group `(?:...)`, a lookahead `(?=...)` and a
//! negative lookahead `(?!...)`, inside which `Parser::group` refuses a capturing group, nested to at
//! most [`MAX_NESTING`]; alternation `|`, with empty alternatives; and the greedy quantifiers `*`,
//! `+`, `?` and `{n}`, with `n` at most [`MAX_COUNT`], behind a literal, an escape, `.`, a class or a
//! group whose body cannot match the empty text.
//!
//! The search tries alternatives from left to right, and a quantifier takes all it can and gives back
//! one item at a time. The search tests a lookahead once at its position without advancing, and a
//! positive one keeps what its groups captured. `^` holds at the line's start,
//! `$` at its end and ahead of one final line feed, and `.` takes any character but a line feed. `\d`,
//! `\w` and `\S` hold the members that Python 3.9's `re` gives them in a `str` pattern. Spans count
//! code points of the line. The backtracking state stands in a vector on the heap, and the call depth
//! grows with the nesting of lookaheads alone.

use std::fmt;
use std::sync::LazyLock;

use crate::classes::{Class, NONSPACE};
use crate::python::{DIGIT, WORD};

/// The most steps one call of [`Pattern::search`] takes over all its start positions, where a step is
/// one test of the line at one position by a literal, a class, `.`, `^`, `$` or a lookahead. If another
/// step would exceed the bound, the matcher stops the search and returns [`StepsExceeded`]. The
/// patterns of the test inventory and of its self-test take at most 2,849 steps on the lines their
/// rows' tests print.
pub const MAX_STEPS: u64 = 16_777_216;

/// The deepest nesting of groups and lookaheads that [`Pattern::compile`] reads. A search calls itself
/// once for each lookahead it enters, so this bound also bounds the depth of those calls.
pub const MAX_NESTING: usize = 32;

/// The largest `n` of a count `{n}`. A repeat that runs its count takes at least `n` steps, so a count
/// above [`MAX_STEPS`] could never complete.
pub const MAX_COUNT: u64 = MAX_STEPS;

static DIGITS: LazyLock<Class> = LazyLock::new(|| Class::new(&DIGIT));
static WORDS: LazyLock<Class> = LazyLock::new(|| Class::new(&WORD));
static NONSPACES: LazyLock<Class> = LazyLock::new(|| Class::new(NONSPACE));

/// The construct that [`Pattern::compile`] rejected and its position in code points of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrammarRefusal {
    construct: String,
    at: usize,
}

impl GrammarRefusal {
    pub fn construct(&self) -> &str {
        &self.construct
    }

    pub fn at(&self) -> usize {
        self.at
    }
}

impl fmt::Display for GrammarRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "the pattern holds {} at position {}",
            self.construct, self.at
        )
    }
}

impl std::error::Error for GrammarRefusal {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepsExceeded {
    bound: u64,
}

impl StepsExceeded {
    pub fn bound(&self) -> u64 {
        self.bound
    }
}

impl fmt::Display for StepsExceeded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the search took more than {} steps", self.bound)
    }
}

impl std::error::Error for StepsExceeded {}

/// Group 1 of a match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Group {
    /// The pattern holds no capturing group.
    Absent,
    /// The path of the match passes no capture of group 1.
    Unset,
    /// The last capture of group 1 on the path of the match, as a span of code points and its text.
    Set {
        start: usize,
        end: usize,
        text: String,
    },
}

/// The match at the leftmost start of a line, with group 1 of its path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    start: usize,
    end: usize,
    group: Group,
}

impl Match {
    /// The match's start and end, in code points of the line.
    pub fn span(&self) -> (usize, usize) {
        (self.start, self.end)
    }

    /// Group 1 of the match, the group a row's `member` names.
    pub fn group(&self) -> &Group {
        &self.group
    }
}

/// A compiled pattern: its program, the count of its capturing groups and whether its one alternative
/// opens with `^`, which holds at position 0 alone.
#[derive(Debug, Clone)]
pub struct Pattern {
    program: Vec<Op>,
    groups: usize,
    counters: usize,
    anchored: bool,
}

/// A class that a literal, an escape or a bracket class tests.
#[derive(Debug, Clone)]
enum Set {
    Digit,
    Word,
    NonSpace,
    Ranges(Vec<(char, char)>),
}

impl Set {
    fn contains(&self, c: char) -> bool {
        match self {
            Set::Digit => DIGITS.contains(c),
            Set::Word => WORDS.contains(c),
            Set::NonSpace => NONSPACES.contains(c),
            Set::Ranges(ranges) => ranges.iter().any(|&(low, high)| low <= c && c <= high),
        }
    }
}

/// The parsed form of an item.
enum Node {
    Start,
    End,
    Char(char),
    Any,
    Set(Set),
    /// `capture` holds the capturing group's 1-based number.
    Group {
        capture: Option<usize>,
        body: Vec<Vec<Node>>,
    },
    Look {
        negative: bool,
        body: Vec<Vec<Node>>,
    },
    Repeat {
        item: Box<Node>,
        quantifier: Quantifier,
    },
}

#[derive(Debug, Clone, Copy)]
enum Quantifier {
    Star,
    Plus,
    Optional,
    Count(u64),
}

/// One instruction of a compiled program; a jump names the index of its target.
#[derive(Debug, Clone)]
enum Op {
    Start,
    End,
    Char(char),
    Any,
    Set(Set),
    /// Continue at the first target, and at the second when the first fails.
    Split(usize, usize),
    Jump(usize),
    /// Record the position as group 1's start (slot 0) or end (slot 1).
    Save(usize),
    /// A lookahead whose body follows and ends in [`Op::Match`]; `next` follows the body.
    Look {
        negative: bool,
        next: usize,
    },
    /// Set a counter of a count `{n}` to 0.
    CountStart(usize),
    /// Run the item that follows while the counter is under `times`, then continue at `exit`.
    Count {
        counter: usize,
        times: u64,
        exit: usize,
    },
    Match,
}

impl Pattern {
    /// Compiles `text`, or names the first construct outside the grammar and its position.
    pub fn compile(text: &str) -> Result<Self, GrammarRefusal> {
        let mut parser = Parser {
            chars: text.chars().collect(),
            at: 0,
            groups: 0,
            negative: false,
        };
        let body = parser.alternation(0)?;
        if parser.at < parser.chars.len() {
            return Err(parser.refusal(parser.at, "a `)` that closes no group"));
        }
        let anchored =
            matches!(body.as_slice(), [only] if matches!(only.first(), Some(Node::Start)));
        let mut compiler = Compiler::default();
        compiler.alternation(&body);
        compiler.program.push(Op::Match);
        Ok(Self {
            program: compiler.program,
            groups: parser.groups,
            counters: compiler.counters,
            anchored,
        })
    }

    /// The count of capturing groups, those inside lookaheads included.
    pub fn groups(&self) -> usize {
        self.groups
    }

    /// The match at the leftmost start of `line`, within [`MAX_STEPS`] steps.
    pub fn search(&self, line: &str) -> Result<Option<Match>, StepsExceeded> {
        self.search_within(line, MAX_STEPS).map(|(found, _)| found)
    }

    /// The match at the leftmost start of `line` and the steps the search took, or the fault of a
    /// search that needs more than `bound` steps.
    fn search_within(&self, line: &str, bound: u64) -> Result<(Option<Match>, u64), StepsExceeded> {
        let chars: Vec<char> = line.chars().collect();
        let mut machine = Machine {
            program: &self.program,
            line: &chars,
            slots: [None; 2],
            counters: vec![0; self.counters],
            steps: 0,
            bound,
        };
        let last = if self.anchored { 0 } else { chars.len() };
        for start in 0..=last {
            machine.slots = [None; 2];
            if let Some(end) = machine.run(0, start)? {
                let group = match machine.slots {
                    _ if self.groups == 0 => Group::Absent,
                    [Some(from), Some(to)] => Group::Set {
                        start: from,
                        end: to,
                        text: chars[from..to].iter().collect(),
                    },
                    _ => Group::Unset,
                };
                return Ok((Some(Match { start, end, group }), machine.steps));
            }
        }
        Ok((None, machine.steps))
    }
}

/// `at` indexes the next character of `chars`; `groups` counts the capturing groups read so far, and
/// `negative` holds while the reader is inside a negative lookahead.
struct Parser {
    chars: Vec<char>,
    at: usize,
    groups: usize,
    negative: bool,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += 1;
        Some(c)
    }

    fn refusal(&self, at: usize, construct: &str) -> GrammarRefusal {
        GrammarRefusal {
            construct: construct.to_owned(),
            at,
        }
    }

    /// Reads alternatives up to a `)` or the text's end; `depth` counts the groups around them.
    fn alternation(&mut self, depth: usize) -> Result<Vec<Vec<Node>>, GrammarRefusal> {
        let mut alternatives = vec![self.sequence(depth)?];
        while self.peek() == Some('|') {
            self.at += 1;
            alternatives.push(self.sequence(depth)?);
        }
        Ok(alternatives)
    }

    fn sequence(&mut self, depth: usize) -> Result<Vec<Node>, GrammarRefusal> {
        let mut items = Vec::new();
        while !matches!(self.peek(), None | Some('|' | ')')) {
            let item = self.item(depth)?;
            items.push(self.quantified(item)?);
        }
        Ok(items)
    }

    fn item(&mut self, depth: usize) -> Result<Node, GrammarRefusal> {
        let at = self.at;
        let Some(c) = self.next() else {
            unreachable!("a sequence reads an item ahead of the text's end alone");
        };
        match c {
            '^' if at == 0 => Ok(Node::Start),
            '^' => Err(self.refusal(at, "`^` behind the pattern's first character")),
            '$' => Ok(Node::End),
            '.' => Ok(Node::Any),
            '[' => self.class(at),
            '(' => self.group(at, depth),
            '\\' => self.escape(at),
            '*' | '+' | '?' => Err(self.refusal(at, "a quantifier with no item to repeat")),
            '{' => Err(self.refusal(at, "a `{` that opens no count `{n}`")),
            ']' => Err(self.refusal(at, "a `]` outside a class")),
            '}' => Err(self.refusal(at, "a `}` that closes no count")),
            c => Ok(Node::Char(c)),
        }
    }

    fn escape(&mut self, at: usize) -> Result<Node, GrammarRefusal> {
        match self.next() {
            None => Err(self.refusal(at, "a `\\` at the pattern's end")),
            Some(c @ ('.' | '[' | ']' | '{' | '}')) => Ok(Node::Char(c)),
            Some('d') => Ok(Node::Set(Set::Digit)),
            Some('w') => Ok(Node::Set(Set::Word)),
            Some('S') => Ok(Node::Set(Set::NonSpace)),
            Some(c) => Err(self.refusal(at, &format!("the escape `\\{c}`"))),
        }
    }

    /// Reads a bracket class behind its `[` at `at`.
    fn class(&mut self, at: usize) -> Result<Node, GrammarRefusal> {
        if self.peek() == Some('^') {
            return Err(self.refusal(at, "a negated class"));
        }
        let mut ranges = Vec::new();
        loop {
            let here = self.at;
            let Some(low) = self.next() else {
                return Err(self.refusal(at, "a class with no closing `]`"));
            };
            match low {
                ']' if ranges.is_empty() => {
                    return Err(self.refusal(here, "a `]` first in a class"));
                }
                ']' => return Ok(Node::Set(Set::Ranges(ranges))),
                '\\' => return Err(self.refusal(here, "an escape inside a class")),
                '[' => return Err(self.refusal(here, "a `[` inside a class")),
                '-' if self.peek() == Some(']') => ranges.push(('-', '-')),
                '-' => {
                    return Err(
                        self.refusal(here, "a `-` that opens no range ahead of a class's `]`")
                    );
                }
                _ if self.peek() == Some('-')
                    && !matches!(self.chars.get(self.at + 1), None | Some(']')) =>
                {
                    self.at += 1;
                    let Some(high) = self.next() else {
                        unreachable!("the range's end was read ahead");
                    };
                    if matches!(high, '\\' | '[' | '-') {
                        return Err(self.refusal(here, "a range that ends in `\\`, `[` or `-`"));
                    }
                    if high < low {
                        return Err(self.refusal(here, "a range whose end precedes its start"));
                    }
                    ranges.push((low, high));
                }
                _ => ranges.push((low, low)),
            }
        }
    }

    /// Reads a group behind its `(` at `at`, inside `depth` other groups.
    fn group(&mut self, at: usize, depth: usize) -> Result<Node, GrammarRefusal> {
        if depth == MAX_NESTING {
            return Err(self.refusal(at, &format!("a group nested deeper than {MAX_NESTING}")));
        }
        let (look, capture) = if self.peek() == Some('?') {
            self.at += 1;
            match (self.next(), self.peek()) {
                (Some(':'), _) => (None, None),
                (Some('='), _) => (Some(false), None),
                (Some('!'), _) => (Some(true), None),
                (Some('<'), Some('=' | '!')) => return Err(self.refusal(at, "a lookbehind")),
                (Some('<' | 'P'), Some('<')) | (Some('<'), _) => {
                    return Err(self.refusal(at, "a named group"));
                }
                (Some('P'), Some('=')) => return Err(self.refusal(at, "a named reference")),
                (Some('#'), _) => return Err(self.refusal(at, "a comment")),
                (Some('('), _) => return Err(self.refusal(at, "a conditional")),
                (Some('a' | 'i' | 'L' | 'm' | 's' | 'u' | 'x' | '-'), _) => {
                    return Err(self.refusal(at, "an inline flag"));
                }
                _ => return Err(self.refusal(at, "an unknown group extension")),
            }
        } else if self.negative {
            return Err(self.refusal(at, "a capturing group inside a negative lookahead"));
        } else {
            self.groups += 1;
            (None, Some(self.groups))
        };
        let outer = self.negative;
        self.negative |= look == Some(true);
        let body = self.alternation(depth + 1)?;
        self.negative = outer;
        if self.next() != Some(')') {
            return Err(self.refusal(at, "a group with no closing `)`"));
        }
        Ok(match look {
            Some(negative) => Node::Look { negative, body },
            None => Node::Group { capture, body },
        })
    }

    /// Reads the quantifier behind `item`, where one stands.
    fn quantified(&mut self, item: Node) -> Result<Node, GrammarRefusal> {
        let at = self.at;
        let (quantifier, width) = match self.peek() {
            Some('*') => (Quantifier::Star, 1),
            Some('+') => (Quantifier::Plus, 1),
            Some('?') => (Quantifier::Optional, 1),
            Some('{') => match self.count(at)? {
                Some((times, width)) => (Quantifier::Count(times), width),
                None => return Ok(item),
            },
            _ => return Ok(item),
        };
        match item {
            Node::Start | Node::End => {
                return Err(self.refusal(at, "a quantifier behind `^` or `$`"));
            }
            Node::Look { .. } => return Err(self.refusal(at, "a quantifier behind a lookahead")),
            _ if nullable(&item) => {
                return Err(self.refusal(
                    at,
                    "a quantifier behind a group that can match the empty text",
                ));
            }
            _ => {}
        }
        self.at += width;
        match self.peek() {
            Some('?') => Err(self.refusal(self.at, "a lazy quantifier")),
            Some('*' | '+') => Err(self.refusal(self.at, "a quantifier behind a quantifier")),
            Some('{') if self.count(self.at)?.is_some() => {
                Err(self.refusal(self.at, "a quantifier behind a quantifier"))
            }
            _ => Ok(Node::Repeat {
                item: Box::new(item),
                quantifier,
            }),
        }
    }

    /// The count `{n}` whose `{` stands at `at`, with its width in characters, or `None` where the
    /// text there is no count.
    fn count(&self, at: usize) -> Result<Option<(u64, usize)>, GrammarRefusal> {
        let digits = &self.chars[at + 1..];
        let width = digits.iter().take_while(|c| c.is_ascii_digit()).count();
        match digits.get(width) {
            Some('}') if width > 0 => {}
            Some(',') => return Err(self.refusal(at, "a count range `{m,n}`")),
            _ => return Ok(None),
        }
        let times = digits[..width].iter().fold(0_u64, |times, c| {
            times
                .saturating_mul(10)
                .saturating_add(c.to_digit(10).map_or(0, u64::from))
        });
        if times > MAX_COUNT {
            return Err(self.refusal(at, &format!("a count above {MAX_COUNT}")));
        }
        Ok(Some((times, width + 2)))
    }
}

fn nullable(node: &Node) -> bool {
    match node {
        Node::Start | Node::End | Node::Look { .. } => true,
        Node::Char(_) | Node::Any | Node::Set(_) => false,
        Node::Group { body, .. } => body.iter().any(|items| items.iter().all(nullable)),
        Node::Repeat { item, quantifier } => {
            matches!(
                quantifier,
                Quantifier::Star | Quantifier::Optional | Quantifier::Count(0)
            ) || nullable(item)
        }
    }
}

/// `counters` counts the counters that the program's counts `{n}` hold.
#[derive(Default)]
struct Compiler {
    program: Vec<Op>,
    counters: usize,
}

impl Compiler {
    /// Returns the index where the caller patches the instruction once its target is known.
    fn placeholder(&mut self) -> usize {
        self.program.push(Op::Match);
        self.program.len() - 1
    }

    fn alternation(&mut self, alternatives: &[Vec<Node>]) {
        let mut ends = Vec::new();
        for (at, items) in alternatives.iter().enumerate() {
            let split = (at + 1 < alternatives.len()).then(|| self.placeholder());
            for item in items {
                self.node(item);
            }
            if let Some(split) = split {
                ends.push(self.placeholder());
                self.program[split] = Op::Split(split + 1, self.program.len());
            }
        }
        let end = self.program.len();
        for at in ends {
            self.program[at] = Op::Jump(end);
        }
    }

    fn node(&mut self, node: &Node) {
        match node {
            Node::Start => self.program.push(Op::Start),
            Node::End => self.program.push(Op::End),
            Node::Char(c) => self.program.push(Op::Char(*c)),
            Node::Any => self.program.push(Op::Any),
            Node::Set(set) => self.program.push(Op::Set(set.clone())),
            Node::Group { capture, body } => {
                let saves = *capture == Some(1);
                if saves {
                    self.program.push(Op::Save(0));
                }
                self.alternation(body);
                if saves {
                    self.program.push(Op::Save(1));
                }
            }
            Node::Look { negative, body } => {
                let look = self.placeholder();
                self.alternation(body);
                self.program.push(Op::Match);
                self.program[look] = Op::Look {
                    negative: *negative,
                    next: self.program.len(),
                };
            }
            Node::Repeat { item, quantifier } => self.repeat(item, *quantifier),
        }
    }

    /// For `*`, `+` and `?`, `Split` prefers the item's branch over the exit, which makes the repeat
    /// greedy.
    fn repeat(&mut self, item: &Node, quantifier: Quantifier) {
        match quantifier {
            Quantifier::Star => {
                let split = self.placeholder();
                self.node(item);
                self.program.push(Op::Jump(split));
                self.program[split] = Op::Split(split + 1, self.program.len());
            }
            Quantifier::Plus => {
                let head = self.program.len();
                self.node(item);
                let next = self.program.len() + 1;
                self.program.push(Op::Split(head, next));
            }
            Quantifier::Optional => {
                let split = self.placeholder();
                self.node(item);
                self.program[split] = Op::Split(split + 1, self.program.len());
            }
            Quantifier::Count(times) => {
                let counter = self.counters;
                self.counters += 1;
                self.program.push(Op::CountStart(counter));
                let head = self.placeholder();
                self.node(item);
                self.program.push(Op::Jump(head));
                self.program[head] = Op::Count {
                    counter,
                    times,
                    exit: self.program.len(),
                };
            }
        }
    }
}

/// An entry of the backtracking stack: a branch to resume, or the value a slot or a counter held
/// ahead of a change that a failure undoes.
enum Frame {
    Resume { pc: usize, at: usize },
    Slot { slot: usize, old: Option<usize> },
    Counter { counter: usize, old: u64 },
}

/// The state of one search: `slots` hold group 1's start and end, and `steps` counts the steps taken
/// over every start position against `bound`.
struct Machine<'a> {
    program: &'a [Op],
    line: &'a [char],
    slots: [Option<usize>; 2],
    counters: Vec<u64>,
    steps: u64,
    bound: u64,
}

impl Machine<'_> {
    fn step(&mut self) -> Result<(), StepsExceeded> {
        if self.steps == self.bound {
            return Err(StepsExceeded { bound: self.bound });
        }
        self.steps += 1;
        Ok(())
    }

    /// Runs the program from `pc` at position `at` to its first [`Op::Match`] and returns the position
    /// there, or `None` once every branch has failed. Each failure restores the slots and counters to
    /// their values at the branch it resumes, so the slots on a match are those of its own path.
    fn run(&mut self, mut pc: usize, mut at: usize) -> Result<Option<usize>, StepsExceeded> {
        let program = self.program;
        let mut stack = Vec::new();
        loop {
            let held = match &program[pc] {
                Op::Start => {
                    self.step()?;
                    at == 0
                }
                Op::End => {
                    self.step()?;
                    let len = self.line.len();
                    at == len || (at + 1 == len && self.line[at] == '\n')
                }
                Op::Char(c) => {
                    self.step()?;
                    self.advance(&mut at, |found| found == *c)
                }
                Op::Any => {
                    self.step()?;
                    self.advance(&mut at, |found| found != '\n')
                }
                Op::Set(set) => {
                    self.step()?;
                    self.advance(&mut at, |found| set.contains(found))
                }
                Op::Split(first, second) => {
                    stack.push(Frame::Resume { pc: *second, at });
                    pc = *first;
                    continue;
                }
                Op::Jump(target) => {
                    pc = *target;
                    continue;
                }
                Op::Save(slot) => {
                    stack.push(Frame::Slot {
                        slot: *slot,
                        old: self.slots[*slot],
                    });
                    self.slots[*slot] = Some(at);
                    true
                }
                Op::CountStart(counter) => {
                    stack.push(Frame::Counter {
                        counter: *counter,
                        old: self.counters[*counter],
                    });
                    self.counters[*counter] = 0;
                    true
                }
                Op::Count {
                    counter,
                    times,
                    exit,
                } => {
                    let count = self.counters[*counter];
                    if count == *times {
                        pc = *exit;
                        continue;
                    }
                    stack.push(Frame::Counter {
                        counter: *counter,
                        old: count,
                    });
                    self.counters[*counter] = count + 1;
                    true
                }
                // A nested run returns at `Op::Match` with its slot changes intact, so the outer stack
                // takes one undo frame for each slot that a held positive lookahead changed.
                Op::Look { negative, next } => {
                    self.step()?;
                    let before = self.slots;
                    let found = self.run(pc + 1, at)?.is_some();
                    if found && !*negative {
                        for (slot, &old) in before.iter().enumerate() {
                            if self.slots[slot] != old {
                                stack.push(Frame::Slot { slot, old });
                            }
                        }
                    } else {
                        self.slots = before;
                    }
                    if found != *negative {
                        pc = *next;
                        continue;
                    }
                    false
                }
                Op::Match => return Ok(Some(at)),
            };
            if held {
                pc += 1;
                continue;
            }
            loop {
                match stack.pop() {
                    None => return Ok(None),
                    Some(Frame::Resume {
                        pc: resumed,
                        at: from,
                    }) => {
                        pc = resumed;
                        at = from;
                        break;
                    }
                    Some(Frame::Slot { slot, old }) => self.slots[slot] = old,
                    Some(Frame::Counter { counter, old }) => self.counters[counter] = old,
                }
            }
        }
    }

    fn advance(&self, at: &mut usize, test: impl Fn(char) -> bool) -> bool {
        let held = self.line.get(*at).is_some_and(|&c| test(c));
        *at += usize::from(held);
        held
    }
}

#[cfg(test)]
#[path = "pattern_tests.rs"]
mod tests;
