//! The module parses a sizing row's expression and computes its value and its partial derivative with
//! respect to each input it names.
//!
//! [`Expression::read`] takes an ASCII text of at most [`MAX_EXPRESSION`] code points that holds a sum
//! of products of operands. `+` and `-` join products, `*` and `/` join operands, and each joins from
//! the left. An operand is a name, a literal, a sum in parentheses, or `ceil`, in any number of
//! parentheses, called on one sum with an optional trailing comma. A name is `[A-Za-z_][A-Za-z0-9_]*`;
//! the reader rejects the words of [`KEYWORDS`]. A literal spells a value of [`LITERALS`] as `1`, `2`,
//! or a prefix `0x`, `0o` or `0b` in either case with digits of its base, any leading zeros and at most
//! one `_` ahead of each digit. The reader rejects the text where a letter, a digit, `_` or `.`
//! immediately follows a literal.
//!
//! Spaces, tabs and form feeds separate tokens. A line break is LF, CR or CRLF. Inside parentheses, and
//! after a backslash, a line break joins the next line to the current one. Otherwise, the tokens occupy
//! one line. Each preceding or following line holds only blanks, a comment, or a backslash that joins
//! the next line. Ahead of the first token on its line, and on a final line after the tokens that ends
//! the text without a line break, every space and tab precedes the line's last form feed. A backslash
//! immediately precedes a line break, and the text continues after that break. A `#` where a token may
//! start opens a comment containing printable ASCII, tabs and form feeds up to the line break. At most
//! [`MAX_OPEN`] parentheses are open at once.
//!
//! The reader scans left to right and rejects the text at the first token the grammar rejects. The
//! reader reports a call other than `ceil(x)` when that token is the `(` following a name other than
//! `ceil`, the `.` of a dotted call target, the `)` of an empty call of `ceil`, or the start of a
//! keyword argument or of a second argument of `ceil`. Every other refusal states that the reader
//! expects arithmetic of names and [`LITERALS`].
//!
//! The tree keeps each chain of operands at one level in a vector, so the reader, the evaluation, the
//! walk for names and the tree's drop recurse once per open parenthesis, at most [`MAX_OPEN`] deep.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::malformed;
use crate::decimal::Decimal;
use crate::hit_gate::Refusal;
use crate::json::Value;
use crate::text::{Text, text};

/// The most code points an expression holds.
pub const MAX_EXPRESSION: usize = 2048;

pub const LITERALS: [u32; 2] = [1, 2];

/// The most parentheses open at once.
const MAX_OPEN: usize = 200;

/// The keywords of Python 3.9, which no name spells.
const KEYWORDS: [&str; 36] = [
    "False",
    "None",
    "True",
    "__peg_parser__",
    "and",
    "as",
    "assert",
    "async",
    "await",
    "break",
    "class",
    "continue",
    "def",
    "del",
    "elif",
    "else",
    "except",
    "finally",
    "for",
    "from",
    "global",
    "if",
    "import",
    "in",
    "is",
    "lambda",
    "nonlocal",
    "not",
    "or",
    "pass",
    "raise",
    "return",
    "try",
    "while",
    "with",
    "yield",
];

/// The keywords that start a Python 3.9 expression, and so an argument of a call.
const STARTING_KEYWORDS: [&str; 6] = ["False", "None", "True", "await", "lambda", "not"];

/// The syntax tree of one text; [`Expression::read`] is its sole constructor.
#[derive(Debug)]
pub struct Expression {
    sum: Sum,
}

/// The outcome [`Expression::derive`] returns when the evaluation completes without a fault.
#[derive(Clone, Debug, PartialEq)]
pub enum Derived {
    /// The value, with its partial derivative with respect to each name the expression reads.
    Value {
        value: f64,
        partials: BTreeMap<Text, f64>,
    },
    /// A divisor at or below zero, negative zero included.
    Unbounded,
    /// An integer input past the range of a double, or the ceiling of an infinity.
    Overflow,
}

#[derive(Clone, Copy, Debug)]
enum Operator {
    Add,
    Subtract,
    Multiply,
    Divide,
}

/// Evaluation starts with `first` and applies the operators in `rest` from left to right.
#[derive(Debug)]
struct Chain<T> {
    first: T,
    rest: Vec<(Operator, T)>,
}

type Sum = Chain<Product>;
type Product = Chain<Operand>;

#[derive(Debug)]
enum Operand {
    Name(Text),
    Literal(f64),
    Group(Box<Sum>),
    Ceil(Box<Sum>),
}

type Partials = BTreeMap<Text, f64>;

/// An outcome that ends the evaluation: the first operand from the left that yields one decides it.
enum Stop {
    Unbounded,
    Overflow,
    Fault(Refusal),
}

impl Expression {
    /// # Errors
    ///
    /// `read` returns a refusal of kind [`crate::hit_gate::Kind::Refused`] whose sentence starts
    /// `malformed sizing worksheet: `: `an expression holds more than 2048 characters` for a text of
    /// more than [`MAX_EXPRESSION`] code points. Otherwise, at the first token the grammar rejects, the
    /// refusal says the expression `calls something other than ceil(x)` at the places the module
    /// comment lists, and `is not arithmetic of names and (1, 2)` elsewhere, `(f)(a)` included, and
    /// names the expression by [`Text::repr`].
    pub fn read(text: &Text) -> Result<Self, Refusal> {
        let codes: Vec<u32> = text.code_points().take(MAX_EXPRESSION + 1).collect();
        if codes.len() > MAX_EXPRESSION {
            return Err(malformed(&text!(
                "an expression holds more than ",
                MAX_EXPRESSION,
                " characters"
            )));
        }
        let mut reader = Reader::new(&codes);
        reader.expression().map_err(|departure| {
            let rest = match departure {
                Departure::Calls => " calls something other than ceil(x)".to_owned(),
                Departure::Other => format!(
                    " is not arithmetic of names and ({}, {})",
                    LITERALS[0], LITERALS[1]
                ),
            };
            malformed(&text!("expression ", text.repr(), rest))
        })
    }

    /// Returns the names that occur as operands.
    pub fn names(&self) -> BTreeSet<Text> {
        let mut names = BTreeSet::new();
        self.sum.collect(&mut names);
        names
    }

    /// Evaluates the expression over `env`, which maps each name to its input's value.
    ///
    /// A float is its own value, an integer the nearest double with ties to even, and a boolean 1.0 or
    /// 0.0. `ceil` keeps the partial derivatives of its argument and gives the argument's ceiling plus
    /// 0.0. Each operator is one `f64` operation in the order its partial derivative states, where a
    /// side that lacks a name counts 0.0 for it: `a + b` with `da + db`, `a - b` with `da - db`,
    /// `a * b` with `da * b + a * db`, and `q = a / b` with `(da - q * db) / b`. A partial is NaN or
    /// infinite beside a finite value where an infinite operand meets a side's 0.0.
    ///
    /// # Errors
    ///
    /// A refusal of kind [`crate::hit_gate::Kind::Fault`] where the first operand to stop the
    /// evaluation is a name absent from `env`, a name whose value is a text, a list, an object or null,
    /// or the ceiling of a NaN.
    pub fn derive(&self, env: &BTreeMap<Text, Value>) -> Result<Derived, Refusal> {
        match self.sum.evaluate(env) {
            Ok((value, partials)) => Ok(Derived::Value { value, partials }),
            Err(Stop::Unbounded) => Ok(Derived::Unbounded),
            Err(Stop::Overflow) => Ok(Derived::Overflow),
            Err(Stop::Fault(refusal)) => Err(refusal),
        }
    }
}

/// # Errors
///
/// The refusal of [`Expression::read`].
pub fn names(text: &Text) -> Result<BTreeSet<Text>, Refusal> {
    Ok(Expression::read(text)?.names())
}

trait Node {
    fn evaluate(&self, env: &BTreeMap<Text, Value>) -> Result<(f64, Partials), Stop>;

    fn collect(&self, names: &mut BTreeSet<Text>);
}

impl<T: Node> Node for Chain<T> {
    fn evaluate(&self, env: &BTreeMap<Text, Value>) -> Result<(f64, Partials), Stop> {
        let (mut value, mut partials) = self.first.evaluate(env)?;
        for (operator, operand) in &self.rest {
            let (right, right_partials) = operand.evaluate(env)?;
            (value, partials) = apply(*operator, value, partials, right, right_partials)?;
        }
        Ok((value, partials))
    }

    fn collect(&self, names: &mut BTreeSet<Text>) {
        self.first.collect(names);
        for (_, operand) in &self.rest {
            operand.collect(names);
        }
    }
}

impl Node for Operand {
    fn evaluate(&self, env: &BTreeMap<Text, Value>) -> Result<(f64, Partials), Stop> {
        match self {
            Operand::Name(name) => Ok((
                input(name, env.get(name))?,
                Partials::from([(name.clone(), 1.0)]),
            )),
            Operand::Literal(value) => Ok((*value, Partials::new())),
            Operand::Group(sum) => sum.evaluate(env),
            Operand::Ceil(sum) => {
                let (value, partials) = sum.evaluate(env)?;
                if value.is_nan() {
                    return Err(Stop::Fault(Refusal::fault(text!(
                        "the ceiling of a NaN has no integer value"
                    ))));
                }
                if value.is_infinite() {
                    return Err(Stop::Overflow);
                }
                // Adding 0.0 turns the ceiling -0.0 of a value in (-1, 0] into 0.0.
                Ok((value.ceil() + 0.0, partials))
            }
        }
    }

    fn collect(&self, names: &mut BTreeSet<Text>) {
        match self {
            Operand::Name(name) => {
                names.insert(name.clone());
            }
            Operand::Literal(_) => {}
            Operand::Group(sum) | Operand::Ceil(sum) => sum.collect(names),
        }
    }
}

fn input(name: &Text, value: Option<&Value>) -> Result<f64, Stop> {
    let holds = |kind: &str| {
        Stop::Fault(Refusal::fault(text!(
            "input ",
            name.repr(),
            " holds ",
            kind,
            ", no number"
        )))
    };
    match value {
        None => Err(Stop::Fault(Refusal::fault(text!(
            "input ",
            name.repr(),
            " has no value"
        )))),
        Some(Value::Float(value)) => Ok(*value),
        Some(Value::Integer(integer)) => {
            let value = Decimal::from_integer(integer).nearest();
            if value.is_infinite() {
                Err(Stop::Overflow)
            } else {
                Ok(value)
            }
        }
        Some(Value::Bool(value)) => Ok(if *value { 1.0 } else { 0.0 }),
        Some(Value::String(_)) => Err(holds("a text")),
        Some(Value::Array(_)) => Err(holds("a list")),
        Some(Value::Object(_)) => Err(holds("an object")),
        Some(Value::Null) => Err(holds("null")),
    }
}

fn apply(
    operator: Operator,
    left: f64,
    mut partials: Partials,
    right: f64,
    right_partials: Partials,
) -> Result<(f64, Partials), Stop> {
    if matches!(operator, Operator::Divide) && right <= 0.0 {
        return Err(Stop::Unbounded);
    }
    let value = match operator {
        Operator::Add => left + right,
        Operator::Subtract => left - right,
        Operator::Multiply => left * right,
        Operator::Divide => left / right,
    };
    let partial = |da: f64, db: f64| match operator {
        Operator::Add => da + db,
        Operator::Subtract => da - db,
        Operator::Multiply => da * right + left * db,
        Operator::Divide => (da - value * db) / right,
    };
    for (name, da) in &mut partials {
        *da = partial(*da, right_partials.get(name).copied().unwrap_or(0.0));
    }
    for (name, db) in right_partials {
        partials.entry(name).or_insert_with(|| partial(0.0, db));
    }
    Ok((value, partials))
}

/// The place where the reader rejects a text: `Calls` at a call other than `ceil` of one positional
/// argument, `Other` at every other place.
#[derive(Clone, Copy, Debug)]
enum Departure {
    Calls,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Name(Text),
    Literal(u32),
    Plus,
    Minus,
    Star,
    Slash,
    Comma,
    Equals,
    Open,
    Close,
    Dot,
    Newline,
    End,
    /// A token outside the grammar that starts a Python 3.9 expression: a number of no literal's
    /// spelling, `...`, `~`, `[`, `{` or a quote.
    Foreign,
    Other,
}

const TAB: u32 = 0x09;
const LINE_FEED: u32 = 0x0a;
const FORM_FEED: u32 = 0x0c;
const CARRIAGE_RETURN: u32 = 0x0d;
const SPACE: u32 = 0x20;
const HASH: u32 = 0x23;
const BACKSLASH: u32 = 0x5c;

struct Lexer<'a> {
    codes: &'a [u32],
    at: usize,
    open: usize,
    line_start: bool,
}

impl Lexer<'_> {
    fn code(&self, at: usize) -> Option<u32> {
        self.codes.get(at).copied()
    }

    fn ascii(&self, at: usize) -> Option<char> {
        self.code(at)
            .and_then(char::from_u32)
            .filter(char::is_ascii)
    }

    fn digit(&self, radix: u32) -> Option<u32> {
        self.ascii(self.at).and_then(|c| c.to_digit(radix))
    }

    fn line_break(&self) -> Option<usize> {
        match self.code(self.at) {
            Some(LINE_FEED) => Some(1),
            Some(CARRIAGE_RETURN) if self.code(self.at + 1) == Some(LINE_FEED) => Some(2),
            Some(CARRIAGE_RETURN) => Some(1),
            _ => None,
        }
    }

    fn next(&mut self) -> Token {
        loop {
            let mut blank = false;
            if self.line_start {
                self.line_start = false;
                let indented = self.skip_indentation();
                blank = self.line_break().is_some()
                    || matches!(self.code(self.at), Some(HASH | BACKSLASH));
                if !blank && self.open == 0 && indented {
                    return Token::Other;
                }
            }
            if let Some(token) = self.token(blank) {
                return token;
            }
        }
    }

    /// Skips leading spaces, tabs and form feeds and returns `true` exactly when the last skipped
    /// character is a space or a tab.
    fn skip_indentation(&mut self) -> bool {
        let mut indented = false;
        loop {
            match self.code(self.at) {
                Some(SPACE | TAB) => indented = true,
                Some(FORM_FEED) => indented = false,
                _ => return indented,
            }
            self.at += 1;
        }
    }

    /// Skips a comment up to its line break, and returns `false` at a code point other than printable
    /// ASCII, a tab or a form feed.
    fn skip_comment(&mut self) -> bool {
        while let Some(code) = self.code(self.at) {
            if self.line_break().is_some() {
                break;
            }
            if !(code == TAB || code == FORM_FEED || (0x20..0x7f).contains(&code)) {
                return false;
            }
            self.at += 1;
        }
        true
    }

    /// Returns `None` after a line break that ends a blank line or stands inside parentheses; the next
    /// loop iteration in the same call to `next` processes the following line from its start.
    fn token(&mut self, blank: bool) -> Option<Token> {
        loop {
            while matches!(self.code(self.at), Some(SPACE | TAB | FORM_FEED)) {
                self.at += 1;
            }
            if self.code(self.at) == Some(HASH) && !self.skip_comment() {
                return Some(Token::Other);
            }
            if let Some(length) = self.line_break() {
                self.at += length;
                self.line_start = true;
                return (!blank && self.open == 0).then_some(Token::Newline);
            }
            let Some(code) = self.code(self.at) else {
                return Some(Token::End);
            };
            if code != BACKSLASH {
                return Some(self.word());
            }
            self.at += 1;
            let Some(length) = self.line_break() else {
                return Some(Token::Other);
            };
            self.at += length;
            if self.at == self.codes.len() {
                return Some(Token::Other);
            }
        }
    }

    fn word(&mut self) -> Token {
        let Some(first) = self.ascii(self.at) else {
            return Token::Other;
        };
        let token = match first {
            'A'..='Z' | 'a'..='z' | '_' => {
                let start = self.at;
                while self
                    .ascii(self.at)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                {
                    self.at += 1;
                }
                let name = Text::from_code_points(self.codes[start..self.at].iter().copied())
                    .expect("ASCII code points form a text");
                return Token::Name(name);
            }
            '0'..='9' => return self.literal(),
            '.' if self.ascii(self.at + 1).is_some_and(|c| c.is_ascii_digit()) => {
                if self.fraction(self.at + 1).is_some() {
                    Token::Foreign
                } else {
                    Token::Other
                }
            }
            '.' if self.ascii(self.at + 1) == Some('.') && self.ascii(self.at + 2) == Some('.') => {
                Token::Foreign
            }
            '.' => Token::Dot,
            '(' if self.open == MAX_OPEN => Token::Other,
            '(' => {
                self.open += 1;
                Token::Open
            }
            ')' if self.open == 0 => Token::Other,
            ')' => {
                self.open -= 1;
                Token::Close
            }
            '+' | '-' | '*' | '/' if self.ascii(self.at + 1) == Some('=') => Token::Other,
            '-' if self.ascii(self.at + 1) == Some('>') => Token::Other,
            '*' if self.ascii(self.at + 1) == Some('*') && self.ascii(self.at + 2) == Some('=') => {
                Token::Other
            }
            '+' => Token::Plus,
            '-' => Token::Minus,
            '*' => Token::Star,
            '/' => Token::Slash,
            ',' => Token::Comma,
            '=' if self.ascii(self.at + 1) == Some('=') => Token::Other,
            '=' => Token::Equals,
            '\'' | '"' if !self.string(self.at) => Token::Other,
            '[' | '{' if self.open == MAX_OPEN => Token::Other,
            '~' | '[' | '{' | '\'' | '"' => Token::Foreign,
            _ => Token::Other,
        };
        self.at += 1;
        token
    }

    fn literal(&mut self) -> Token {
        let start = self.at;
        let radix = match (self.ascii(self.at), self.ascii(self.at + 1)) {
            (Some('0'), Some('x' | 'X')) => 16,
            (Some('0'), Some('o' | 'O')) => 8,
            (Some('0'), Some('b' | 'B')) => 2,
            _ => 10,
        };
        let mut value: u32 = 0;
        if radix == 10 {
            value = self.digit(10).expect("a literal starts at a digit");
            self.at += 1;
        } else {
            self.at += 2;
            loop {
                if self.ascii(self.at) == Some('_') {
                    self.at += 1;
                }
                if self.digit(radix).is_none() {
                    return Token::Other;
                }
                while let Some(d) = self.digit(radix) {
                    value = value.saturating_mul(radix).saturating_add(d);
                    self.at += 1;
                }
                if self.ascii(self.at) != Some('_') {
                    break;
                }
            }
        }
        let follows = self
            .ascii(self.at)
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.');
        if follows || !LITERALS.contains(&value) {
            return if self.number(start) {
                Token::Foreign
            } else {
                Token::Other
            };
        }
        Token::Literal(value)
    }

    /// Returns `true` when the digit at `at` starts a Python 3.9 number token: a prefixed integer whose
    /// octal or binary digits no other digit follows, or a decimal integer, float or imaginary number,
    /// where a decimal integer with a leading zero holds zeros alone.
    fn number(&self, at: usize) -> bool {
        let radix = match (self.ascii(at), self.ascii(at + 1)) {
            (Some('0'), Some('x' | 'X')) => 16,
            (Some('0'), Some('o' | 'O')) => 8,
            (Some('0'), Some('b' | 'B')) => 2,
            _ => 10,
        };
        if radix != 10 {
            let Some(end) = self.digits(at + 2, radix, true) else {
                return false;
            };
            return radix == 16 || self.digit_at(end, 10).is_none();
        }
        let Some(end) = self.digits(at, 10, false) else {
            return false;
        };
        let leading_zero = self.ascii(at) == Some('0')
            && self.codes[at..end]
                .iter()
                .any(|&code| (u32::from(b'1')..=u32::from(b'9')).contains(&code));
        match self.ascii(end) {
            Some('.') => self.fraction(end + 1).is_some(),
            Some('e' | 'E' | 'j' | 'J') => self.fraction(end).is_some(),
            _ => !leading_zero,
        }
    }

    /// The end of a run of digits of `radix` from `at`, each with at most one `_` ahead of it, the first
    /// one too where `underscore` holds; `None` where a `_` stands before no digit or no digit starts it.
    fn digits(&self, mut at: usize, radix: u32, underscore: bool) -> Option<usize> {
        if underscore && self.ascii(at) == Some('_') {
            at += 1;
        }
        self.digit_at(at, radix)?;
        loop {
            while self.digit_at(at, radix).is_some() {
                at += 1;
            }
            if self.ascii(at) != Some('_') {
                return Some(at);
            }
            at += 1;
            self.digit_at(at, radix)?;
        }
    }

    /// Returns the index after optional fraction digits and an optional exponent, or `None` where an
    /// underscore in a digit run or an exponent sign lacks a following decimal digit.
    fn fraction(&self, mut at: usize) -> Option<usize> {
        if self.digit_at(at, 10).is_some() {
            at = self.digits(at, 10, false)?;
        }
        if matches!(self.ascii(at), Some('e' | 'E')) {
            let mut exponent = at + 1;
            if matches!(self.ascii(exponent), Some('+' | '-')) {
                exponent += 1;
                self.digit_at(exponent, 10)?;
            }
            if self.digit_at(exponent, 10).is_some() {
                at = self.digits(exponent, 10, false)?;
            }
        }
        Some(at)
    }

    fn digit_at(&self, at: usize, radix: u32) -> Option<u32> {
        self.ascii(at).and_then(|c| c.to_digit(radix))
    }

    /// Returns `true` when the quote at `at` opens a string that closes before the text ends: a
    /// triple-quoted string at three quotes in a row, a single-quoted one at its quote before any line
    /// break a backslash leaves unescaped. The scanner returns `false` on a NUL or surrogate code point.
    fn string(&self, at: usize) -> bool {
        let quote = self.code(at);
        if self.code(at + 1) == quote && self.code(at + 2) != quote {
            return true;
        }
        let triple = self.code(at + 1) == quote;
        let size = if triple { 3 } else { 1 };
        let mut index = at + size;
        let mut run = 0;
        let foreign = |code: u32| code == 0 || (0xd800..=0xdfff).contains(&code);
        while run != size {
            let Some(code) = self.code(index) else {
                return false;
            };
            if foreign(code) {
                return false;
            }
            index += 1;
            if Some(code) == quote {
                run += 1;
                continue;
            }
            run = 0;
            if code == BACKSLASH {
                index += match (self.code(index), self.code(index + 1)) {
                    (None, _) => return false,
                    (Some(escaped), _) if foreign(escaped) => return false,
                    (Some(CARRIAGE_RETURN), Some(LINE_FEED)) => 2,
                    _ => 1,
                };
            } else if !triple && (code == LINE_FEED || code == CARRIAGE_RETURN) {
                return false;
            }
        }
        true
    }
}

struct Reader<'a> {
    lexer: Lexer<'a>,
    ahead: VecDeque<Token>,
}

impl<'a> Reader<'a> {
    fn new(codes: &'a [u32]) -> Self {
        Self {
            lexer: Lexer {
                codes,
                at: 0,
                open: 0,
                line_start: true,
            },
            ahead: VecDeque::new(),
        }
    }

    fn peek(&mut self, index: usize) -> &Token {
        while self.ahead.len() <= index {
            let token = self.lexer.next();
            self.ahead.push_back(token);
        }
        &self.ahead[index]
    }

    fn next(&mut self) -> Token {
        self.peek(0);
        self.ahead.pop_front().expect("peek fills the first token")
    }

    fn expression(&mut self) -> Result<Expression, Departure> {
        let sum = self.sum()?;
        loop {
            match self.next() {
                Token::Newline => {}
                Token::End => return Ok(Expression { sum }),
                _ => return Err(Departure::Other),
            }
        }
    }

    fn sum(&mut self) -> Result<Sum, Departure> {
        let first = self.product()?;
        let mut rest = Vec::new();
        loop {
            let operator = match self.peek(0) {
                Token::Plus => Operator::Add,
                Token::Minus => Operator::Subtract,
                _ => return Ok(Chain { first, rest }),
            };
            self.next();
            rest.push((operator, self.product()?));
        }
    }

    fn product(&mut self) -> Result<Product, Departure> {
        let first = self.operand()?;
        let mut rest = Vec::new();
        loop {
            let operator = match self.peek(0) {
                Token::Star => Operator::Multiply,
                Token::Slash => Operator::Divide,
                _ => return Ok(Chain { first, rest }),
            };
            self.next();
            rest.push((operator, self.operand()?));
        }
    }

    fn operand(&mut self) -> Result<Operand, Departure> {
        match self.next() {
            Token::Name(name) if is_name(&name) => match self.peek(0) {
                Token::Open if name == "ceil" => self.call(),
                Token::Open => Err(Departure::Calls),
                Token::Dot => Err(self.dotted()),
                _ => Ok(Operand::Name(name)),
            },
            Token::Literal(value) => Ok(Operand::Literal(f64::from(value))),
            Token::Open => {
                let sum = self.sum()?;
                if self.next() != Token::Close {
                    return Err(Departure::Other);
                }
                if *self.peek(0) == Token::Open && is_ceil(&sum) {
                    self.call()
                } else {
                    Ok(Operand::Group(Box::new(sum)))
                }
            }
            _ => Err(Departure::Other),
        }
    }

    /// Reads the parenthesized argument of `ceil`, from its opening parenthesis.
    fn call(&mut self) -> Result<Operand, Departure> {
        self.next();
        let keyword = matches!(self.peek(0), Token::Name(name) if is_name(name))
            && *self.peek(1) == Token::Equals;
        if keyword || *self.peek(0) == Token::Close {
            return Err(Departure::Calls);
        }
        let argument = self.sum()?;
        match self.next() {
            Token::Close => {}
            Token::Comma => match self.next() {
                Token::Close => {}
                Token::Name(name)
                    if is_name(&name)
                        || STARTING_KEYWORDS.contains(&name.to_str().unwrap_or_default()) =>
                {
                    return Err(Departure::Calls);
                }
                Token::Literal(_)
                | Token::Open
                | Token::Plus
                | Token::Minus
                | Token::Star
                | Token::Foreign => return Err(Departure::Calls),
                _ => return Err(Departure::Other),
            },
            _ => return Err(Departure::Other),
        }
        Ok(Operand::Ceil(Box::new(argument)))
    }

    /// Reads the `.name` links behind a name: `Calls` where a `(` follows the last one.
    fn dotted(&mut self) -> Departure {
        loop {
            self.next();
            if !matches!(self.next(), Token::Name(name) if is_name(&name)) {
                return Departure::Other;
            }
            match self.peek(0) {
                Token::Dot => {}
                Token::Open => return Departure::Calls,
                _ => return Departure::Other,
            }
        }
    }
}

fn is_name(word: &Text) -> bool {
    !KEYWORDS.iter().any(|keyword| word == keyword)
}

/// Whether `sum` is the name `ceil` inside any number of parentheses.
fn is_ceil(sum: &Sum) -> bool {
    if !sum.rest.is_empty() || !sum.first.rest.is_empty() {
        return false;
    }
    match &sum.first.first {
        Operand::Name(name) => *name == "ceil",
        Operand::Group(inner) => is_ceil(inner),
        Operand::Literal(_) | Operand::Ceil(_) => false,
    }
}

#[cfg(test)]
#[path = "expression_tests.rs"]
mod tests;
