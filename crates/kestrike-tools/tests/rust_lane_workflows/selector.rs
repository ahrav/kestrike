//! This module parses runner selectors of the form
//! `"${{ (github.event_name == '<word>' || ...) && '<word>' || '<word>' }}"`, where a word is one or more
//! of Python's word characters or `-`. Spaces, tabs and form feeds may stand between two tokens and behind
//! the last token, and ahead of the first token where a form feed ends them. A `||` ahead of
//! `github.event_name` has white space between them. If a selector starts with `"${{ `,
//! [`Selector::read`] requires it to match this grammar.

use kestrike_tools::classes::is_word;

/// [`Selector::label`] returns one label for every event, or `then` on the events the selector names
/// and `otherwise` on the rest. An event matches a name under ASCII case folding
/// (`eq_ignore_ascii_case`); GitHub's `==` ignores case when it compares strings, and the two agree
/// on ASCII names.
#[derive(Debug, PartialEq, Eq)]
pub enum Selector {
    Label(String),
    Choice {
        events: Vec<String>,
        then: String,
        otherwise: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Open,
    Close,
    Equal,
    And,
    Or,
    Event,
    Word(String),
}

impl Selector {
    /// `read` parses a selector starting with `"${{ ` by the module's grammar; any other selector is the
    /// label itself.
    ///
    /// # Errors
    ///
    /// `read` returns an error for a selector starting with `"${{ ` that lacks the suffix ` }}"`, or
    /// whose expression violates the grammar.
    pub fn read(selector: &str) -> Result<Self, String> {
        let Some(open) = selector.strip_prefix("\"${{ ") else {
            return Ok(Self::Label(selector.to_owned()));
        };
        let expression = open
            .strip_suffix(" }}\"")
            .ok_or_else(|| format!("the selector {selector} does not end with ` }}}}\"`"))?;
        let tokens = tokens(expression).map_err(|reason| format!("{selector}: {reason}"))?;
        choice(&tokens).map_err(|reason| {
            format!(
                "the selector {selector} has another shape than the runner-label grammar: {reason}"
            )
        })
    }

    pub fn label(&self, event: &str) -> &str {
        match self {
            Self::Label(label) => label,
            Self::Choice {
                events,
                then,
                otherwise,
            } => {
                if events.iter().any(|named| named.eq_ignore_ascii_case(event)) {
                    then
                } else {
                    otherwise
                }
            }
        }
    }
}

fn choice(tokens: &[Token]) -> Result<Selector, &'static str> {
    let mut rest = tokens
        .strip_prefix(&[Token::Open])
        .ok_or("no opening parenthesis")?;
    let mut events = Vec::new();
    loop {
        let [Token::Event, Token::Equal, Token::Word(event), tail @ ..] = rest else {
            return Err("a comparison other than github.event_name == '<word>'");
        };
        events.push(event.clone());
        match tail.split_first() {
            Some((Token::Or, behind)) => rest = behind,
            Some((Token::Close, behind)) => {
                rest = behind;
                break;
            }
            _ => return Err("a comparison followed by neither || nor )"),
        }
    }
    let [
        Token::And,
        Token::Word(then),
        Token::Or,
        Token::Word(otherwise),
    ] = rest
    else {
        return Err("a tail other than && '<word>' || '<word>'");
    };
    Ok(Selector::Choice {
        events,
        then: then.clone(),
        otherwise: otherwise.clone(),
    })
}

fn tokens(expression: &str) -> Result<Vec<Token>, String> {
    let mut rest = expression.trim_start_matches(SEPARATORS);
    let leading = &expression[..expression.len() - rest.len()];
    if !leading.is_empty() && !leading.ends_with('\u{c}') {
        return Err("the expression opens with white space".to_owned());
    }
    let mut tokens = Vec::new();
    while let Some(first) = rest.chars().next() {
        let (token, length) = match first {
            '(' => (Token::Open, 1),
            ')' => (Token::Close, 1),
            '=' if rest.starts_with("==") => (Token::Equal, 2),
            '&' if rest.starts_with("&&") => (Token::And, 2),
            '|' if rest.starts_with("||") => (Token::Or, 2),
            '\'' => {
                let word = rest[1..]
                    .split_once('\'')
                    .map(|(word, _)| word)
                    .filter(|word| !word.is_empty() && word.chars().all(is_word_or_dash))
                    .ok_or_else(|| format!("no quoted word opens {rest}"))?;
                (Token::Word(word.to_owned()), word.len() + 2)
            }
            c if is_word(c) => {
                let name = rest
                    .split(|c: char| !(is_word(c) || c == '.'))
                    .next()
                    .unwrap_or_default();
                if name != "github.event_name" {
                    return Err(format!("the name {name} is not github.event_name"));
                }
                (Token::Event, name.len())
            }
            other => {
                return Err(format!(
                    "the grammar holds no token that opens with {other:?}"
                ));
            }
        };
        if matches!(token, Token::And | Token::Or) && rest[length..].starts_with(is_word) {
            return Err(format!("an operator joins the name behind it in {rest}"));
        }
        tokens.push(token);
        rest = rest[length..].trim_start_matches(SEPARATORS);
    }
    Ok(tokens)
}

const SEPARATORS: [char; 3] = [' ', '\t', '\u{c}'];

fn is_word_or_dash(c: char) -> bool {
    is_word(c) || c == '-'
}
