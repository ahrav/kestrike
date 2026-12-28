//! [`held`] checks the landed format table of the rollout cases against the scanned head's history.
//!
//! The file at [`SOURCE`] declares `TABLE`, the format table of the file's build, and `LANDED`, the format
//! table that the rollout cases compare with `TABLE`.
//!
//! LANDED-PARENT: at a head whose file declares `TABLE`, `LANDED` equals the `TABLE` at a parent of the
//! last change. The walk starts at the head and reads Git's simplified history of the file. From a commit it
//! steps to a parent whose `TABLE` equals the commit's `TABLE`: at a merge whose file equals a parent's file
//! that is the first such parent, and elsewhere the first parent with an equal `TABLE`. The last change is the
//! first commit of the walk whose `TABLE` differs from the `TABLE` of every parent. The `TABLE` of a parent
//! that declares none is that of the nearest older commit that declares one ([`nearest`]), so a table that one
//! commit removes and a later one restores is compared with the table it was. Where one parent of the last
//! change has a `TABLE` in this sense and another has none, [`held`] skips the `LANDED` comparison and returns
//! a notice naming that parent. [`held`] reads the head's history alone, so every caller gets the same verdict
//! for the same head.
//!
//! Two tables are equal when both name the same families and give each family the same four bounds as
//! numbers, in any order of rows.

use std::collections::HashMap;

use crate::environ::Environ;
use crate::git::{blob_bytes, git_text};
use crate::rust_text::{Lexeme, lexemes};

use super::Failure;
use super::finding::short;
use super::tree::files;

pub(super) const SOURCE: &str = "crates/kestrike/src/failover/rollout_tests/landed.rs";

/// A family's name, then the family's two read bounds and two write bounds.
pub(super) type Row = (String, [u32; 4]);

enum Token<'s> {
    Word(&'s str),
    Text(&'s str),
    Mark(char),
}

/// `tokens` skips comments and treats each literal as one token, so only code declares or closes a table.
fn tokens(source: &str) -> Result<Vec<Token<'_>>, String> {
    let mut found = Vec::new();
    let mut spans = lexemes(source).into_iter().peekable();
    let mut at = 0;
    while at < source.len() {
        if let Some(&(kind, start, end)) = spans.peek()
            && start == at
        {
            spans.next();
            let span = &source[start..end];
            let inner = span
                .strip_prefix('"')
                .and_then(|rest| rest.strip_suffix('"'));
            match kind {
                Lexeme::Unclosed => return Err("it holds a comment that never closes".to_owned()),
                Lexeme::Comment => {}
                Lexeme::String => found.push(match inner {
                    Some(text) if !text.contains('\\') => Token::Text(text),
                    _ => Token::Mark('"'),
                }),
                Lexeme::Char => found.push(Token::Mark('\'')),
            }
            at = end;
            continue;
        }
        let next = spans.peek().map_or(source.len(), |&(_, start, _)| start);
        let rest = &source[at..next];
        let word: usize = rest
            .chars()
            .take_while(|here| here.is_alphanumeric() || *here == '_')
            .map(char::len_utf8)
            .sum();
        if word > 0 {
            found.push(Token::Word(&rest[..word]));
            at += word;
            continue;
        }
        let here = rest
            .chars()
            .next()
            .expect("the offset lies inside the text");
        if !here.is_whitespace() {
            found.push(Token::Mark(here));
        }
        at += here.len_utf8();
    }
    Ok(found)
}

struct Cursor<'t, 's>(std::slice::Iter<'t, Token<'s>>);

impl<'s> Cursor<'_, 's> {
    fn mark(&mut self, wanted: char) -> Option<()> {
        matches!(self.0.next()?, Token::Mark(mark) if *mark == wanted).then_some(())
    }

    fn word(&mut self, wanted: &str) -> Option<()> {
        matches!(self.0.next()?, Token::Word(word) if *word == wanted).then_some(())
    }

    fn trailing(&mut self, wanted: char) -> bool {
        let next = self.0.clone().next();
        let stands = matches!(next, Some(Token::Mark(mark)) if *mark == wanted);
        if stands {
            self.0.next();
        }
        stands
    }

    fn bound(&mut self) -> Option<u32> {
        match self.0.next()? {
            Token::Word("u32") => {
                self.mark(':')?;
                self.mark(':')?;
                self.word("MAX")?;
                Some(u32::MAX)
            }
            Token::Word(digits) if digits.bytes().all(|byte| byte.is_ascii_digit()) => {
                digits.parse().ok()
            }
            _ => None,
        }
    }

    fn pair(&mut self) -> Option<[u32; 2]> {
        self.mark('(')?;
        let low = self.bound()?;
        self.mark(',')?;
        let high = self.bound()?;
        self.trailing(',');
        self.mark(')')?;
        Some([low, high])
    }

    fn row(&mut self) -> Option<Row> {
        self.mark('(')?;
        let Token::Text(name) = self.0.next()? else {
            return None;
        };
        if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return None;
        }
        self.mark(',')?;
        let [read_low, read_high] = self.pair()?;
        self.mark(',')?;
        let [write_low, write_high] = self.pair()?;
        self.trailing(',');
        self.mark(')')?;
        let bounds = [read_low, read_high, write_low, write_high];
        Some(((*name).to_owned(), bounds))
    }

    fn rows(&mut self) -> Option<Vec<Row>> {
        let mut rows = Vec::new();
        loop {
            if self.trailing(']') {
                break;
            }
            rows.push(self.row()?);
            if !self.trailing(',') {
                self.mark(']')?;
                break;
            }
        }
        self.mark(';')?;
        Some(rows)
    }
}

/// `table` returns the rows for `name` in family order. It returns `Ok(None)` when `source` declares
/// neither a `const` nor a `static` named `name` outside comments and literals.
///
/// # Errors
///
/// `table` propagates tokenization errors and returns an error for duplicate declarations of `name`,
/// duplicate family names, and malformed declarations of `name`. `table` requires the form
/// `const NAME: &[Row] = &[("Family", (a, b), (c, d)), ..];`, where each bound is a decimal `u32` or
/// `u32::MAX`.
pub(super) fn table(source: &str, name: &str) -> Result<Option<Vec<Row>>, String> {
    let tokens = tokens(source)?;
    let declares = |at: &usize| {
        let mut rest = tokens[*at..].iter().peekable();
        if !matches!(rest.next(), Some(Token::Word("const" | "static"))) {
            return false;
        }
        if matches!(rest.peek(), Some(Token::Word("mut"))) {
            rest.next();
        }
        let mut raw = rest.clone();
        if matches!(raw.next(), Some(Token::Word("r")))
            && matches!(raw.next(), Some(Token::Mark('#')))
        {
            rest = raw;
        }
        matches!(rest.next(), Some(Token::Word(word)) if *word == name)
    };
    let mut places = (0..tokens.len()).filter(declares);
    let Some(at) = places.next() else {
        return Ok(None);
    };
    if places.next().is_some() {
        return Err(format!("it declares {name} more than once"));
    }
    let mut cursor = Cursor(tokens[at..].iter());
    let mut read = || {
        cursor.word("const")?;
        cursor.word(name)?;
        for mark in [':', '&', '['] {
            cursor.mark(mark)?;
        }
        cursor.word("Row")?;
        for mark in [']', '=', '&', '['] {
            cursor.mark(mark)?;
        }
        cursor.rows()
    };
    let mut rows = read().ok_or_else(|| {
        format!(
            "it declares {name} in another form than `const {name}: &[Row] = &[(\"Family\", (a, b), (c, d)), ..];` \
             with each bound a decimal u32 or u32::MAX"
        )
    })?;
    rows.sort();
    if let Some(pair) = rows.windows(2).find(|pair| pair[0].0 == pair[1].0) {
        return Err(format!(
            "its table {name} names the family {} more than once",
            pair[0].0
        ));
    }
    Ok(Some(rows))
}

fn refusal(commit: &str, reason: &str) -> Failure {
    Failure::Refused(format!("{SOURCE} at {}: {reason}", short(commit)))
}

/// `built` returns the `TABLE` of the regular file at [`SOURCE`] in `commit`, or `None` when `commit` has
/// no entry at [`SOURCE`] or the file has no `TABLE` declaration.
fn built(environ: &Environ, commit: &str) -> Result<Option<Vec<Row>>, Failure> {
    match source(environ, commit)? {
        Some(text) => table(&text, "TABLE").map_err(|reason| refusal(commit, &reason)),
        None => Ok(None),
    }
}

fn source(environ: &Environ, commit: &str) -> Result<Option<String>, Failure> {
    if files(environ, commit, &[SOURCE])?.is_empty() {
        return Ok(None);
    }
    let mut read = blob_bytes(environ, &[format!("{commit}:{SOURCE}")])?;
    let Some(bytes) = read.pop().flatten() else {
        return Err(refusal(
            commit,
            "the repository lacks the object of the file",
        ));
    };
    let text = String::from_utf8(bytes).map_err(|_| refusal(commit, "it is no UTF-8 text"))?;
    Ok(Some(text))
}

/// `changes` lists each commit of Git's simplified history of [`SOURCE`] from `head`, child before parent,
/// with the commit's parents in that history. Git steps over a commit whose file equals a parent's file,
/// so each listed parent holds the file that the commit's own parent on that side holds.
fn changes(environ: &Environ, head: &str) -> Result<Vec<(String, Vec<String>)>, Failure> {
    let path = format!(":(top,literal){SOURCE}");
    let args = [
        "--no-literal-pathspecs",
        "rev-list",
        "--parents",
        "--topo-order",
        head,
        "--",
        path.as_str(),
    ];
    let listed = git_text(environ, &args)?;
    let commits = listed.lines().map(|line| {
        let mut ids = line.split(' ').map(str::to_owned);
        (ids.next().unwrap_or_default(), ids.collect())
    });
    Ok(commits.collect())
}

/// `nearest` returns `commit` with its `TABLE`, or, where `commit` has none, the first commit of
/// [`changes`] behind it that has one. It returns `None` where no commit there has one.
///
/// # Errors
///
/// `nearest` returns an error if the search exhausts a shallow history without finding `TABLE`: a
/// commit outside the clone can declare it.
fn nearest(environ: &Environ, commit: &str) -> Result<Option<(String, Vec<Row>)>, Failure> {
    if let Some(rows) = built(environ, commit)? {
        return Ok(Some((commit.to_owned(), rows)));
    }
    for (older, _) in changes(environ, commit)? {
        if let Some(rows) = built(environ, &older)? {
            return Ok(Some((older, rows)));
        }
    }
    if shallow(environ)? {
        let reason = "this shallow clone holds no TABLE at or behind it; fetch the whole history";
        return Err(refusal(commit, reason));
    }
    Ok(None)
}

fn own_parents(environ: &Environ, commit: &str) -> Result<Vec<String>, Failure> {
    let walked = git_text(environ, &["rev-list", "--parents", "--max-count=1", commit])?;
    let parents = walked.split_whitespace().skip(1).map(str::to_owned);
    Ok(parents.collect())
}

fn shallow(environ: &Environ) -> Result<bool, Failure> {
    let shallow = git_text(environ, &["rev-parse", "--is-shallow-repository"])?;
    Ok(shallow.trim() == "true")
}

fn shown((name, [read_low, read_high, write_low, write_high]): &Row) -> String {
    format!("(\"{name}\", ({read_low}, {read_high}), ({write_low}, {write_high}))")
}

/// `held` checks LANDED-PARENT at `head`, a full commit id. It passes without a comparison where `head`
/// has no entry at [`SOURCE`], where the file has no `TABLE` declaration, and where [`nearest`] finds no
/// `TABLE` for any parent of the last change. Where it finds one for some parents and none for others, `held`
/// passes without a comparison and returns a notice naming each parent without one.
///
/// # Errors
///
/// When [`nearest`] finds a `TABLE` for every parent of the last change, `held` requires `LANDED` to match
/// one of them. `held` also returns an error for a file that declares `TABLE` without `LANDED`, for a
/// table that [`table`] refuses at the head or at a commit of the walk, for an entry at [`SOURCE`] that
/// [`files`] refuses, for a last change that Git walks as parentless in a shallow repository, and for a
/// failed Git read.
pub(super) fn held(environ: &Environ, head: &str) -> Result<Option<String>, Failure> {
    let Some(text) = source(environ, head)? else {
        return Ok(None);
    };
    let read = |name: &str| table(&text, name).map_err(|reason| refusal(head, &reason));
    let Some(table) = read("TABLE")? else {
        return Ok(None);
    };
    let Some(landed) = read("LANDED")? else {
        return Err(refusal(head, "it declares TABLE and no LANDED"));
    };
    let listed = changes(environ, head)?;
    let parents: HashMap<&str, &[String]> = listed
        .iter()
        .map(|(commit, parents)| (commit.as_str(), parents.as_slice()))
        .collect();
    let Some((first, _)) = listed.first() else {
        return Err(refusal(head, "git lists no commit that wrote the file"));
    };
    let mut at = first.clone();
    loop {
        let mut carried = None;
        for parent in parents.get(at.as_str()).copied().unwrap_or_default() {
            if let Some((older, rows)) = nearest(environ, parent)?
                && rows == table
            {
                carried = Some(older);
                break;
            }
        }
        match carried {
            Some(older) => at = older,
            None => break,
        }
    }
    let at = at.as_str();
    let ahead = own_parents(environ, at)?;
    if ahead.is_empty() && shallow(environ)? {
        return Err(refusal(
            head,
            &format!(
                "this clone's history ends at {} with the last change of TABLE unread; fetch the whole \
                 history",
                short(at)
            ),
        ));
    }
    let mut others = Vec::new();
    let mut unread = Vec::new();
    for parent in &ahead {
        match nearest(environ, parent)? {
            Some(older) => others.push(older),
            None => unread.push(short(parent)),
        }
    }
    if others.is_empty() {
        return Ok(None);
    }
    if !unread.is_empty() {
        return Ok(Some(format!(
            "{SOURCE} at {}: LANDED is compared with no TABLE, because {} ahead of {}, the last change of \
             TABLE, declares none",
            short(head),
            unread.join(" and "),
            short(at)
        )));
    }
    if others.iter().any(|(_, rows)| *rows == landed) {
        return Ok(None);
    }
    let mut reason = format!(
        "LANDED differs from each TABLE ahead of {}, the last change of TABLE",
        short(at)
    );
    for (parent, rows) in &others {
        let lacks = rows.iter().filter(|row| !landed.contains(row));
        let holds = landed.iter().filter(|row| !rows.contains(row));
        let differences: Vec<String> = lacks
            .map(|row| format!("LANDED lacks {}", shown(row)))
            .chain(holds.map(|row| format!("LANDED holds {}", shown(row))))
            .collect();
        reason.push_str(&format!(
            "; the TABLE of {}: {}",
            short(parent),
            differences.join(", ")
        ));
    }
    Err(refusal(head, &reason))
}

#[cfg(test)]
#[path = "landed_tests.rs"]
mod tests;
