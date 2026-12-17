//! The table of cases of a target that runs its own harness. Such a target declares no `#[test]`
//! function for libtest: its root holds one table, `const CASES`, whose entries pair a case's
//! name with the function that runs it, and the target lists and runs those names itself. A
//! reader that asks whether such a target holds a cited case asks this table for the case
//! itself, and not the source for the same spelling.

use std::sync::LazyLock;

use regex::Regex;

use crate::classes::{SPACE, compiled};
use crate::rust_text::code;

/// The head of the table's declaration in masked code, through its name.
static TABLE: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"\bconst{SPACE}+CASES\b")));

/// A string literal that is the whole of a text: group 1 holds the marks of a raw literal, group
/// 2 the literal's text and group 3 the marks behind its closing quote.
static LITERAL: LazyLock<Regex> = LazyLock::new(|| compiled(r##"\A(?:r(#*))?"([^"\\]*)"(#*)\z"##));

/// A name that is the whole of a text.
static NAME: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A[A-Za-z_][A-Za-z0-9_]*\z"));

/// The offset behind the delimiter group that opens at `open` in masked `code`, where `open` is
/// a `(`, a `[` or a `{`: every delimiter between counts, so the group ends at its own closer.
/// `None` where no opener stands at `open` or the group never closes.
fn group_end(code: &str, open: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// The spans of the parts of masked `code` between `from` and `to` that a `,` outside every
/// delimiter group separates, without a last part that holds blanks alone.
fn parts(code: &str, from: usize, to: usize) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let (mut depth, mut start) = (0_usize, from);
    for (at, byte) in code.bytes().enumerate().take(to).skip(from) {
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                found.push((start, at));
                start = at + 1;
            }
            _ => {}
        }
    }
    if !code[start..to].trim().is_empty() {
        found.push((start, to));
    }
    found
}

/// The text of the string literal `written`, a cooked literal with no escape or a raw literal
/// that closes with the marks it opens with.
fn literal(written: &str) -> Option<&str> {
    let found = LITERAL.captures(written)?;
    let opened = found.get(1).map_or(0, |marks| marks.len());
    let closed = found.get(3).map_or(0, |marks| marks.len());
    (opened == closed).then(|| found.get(2).map_or("", |text| text.as_str()))
}

/// The text of the one string constant `name` that `text` declares, whose masked code is
/// `masked`: `const <name>: &str = "<text>";`.
fn constant<'t>(text: &'t str, masked: &str, name: &str) -> Option<&'t str> {
    // The pattern ends at the `=`: the blanks behind it are the literal's own in masked code.
    let head =
        format!(r"\bconst{SPACE}+{name}{SPACE}*:{SPACE}*&{SPACE}*(?:'static{SPACE}+)?str{SPACE}*=");
    let head = compiled(&head);
    let mut declared = head.find_iter(masked);
    let (first, None) = (declared.next()?, declared.next()) else {
        return None;
    };
    let end = first.end() + masked[first.end()..].find(';')?;
    literal(text[first.end()..end].trim())
}

/// `table_cases` returns the names of the cases of the one table `const CASES` that `text`
/// declares, the root of a target that runs its own harness, in the table's order. The table
/// is an array whose entries are tuples, and a case's name is its tuple's first part: a string
/// literal, cooked with no escape or raw, or the name of a string constant that `text`
/// declares once as `const <name>: &str = "<text>";`. An entry behind an attribute is a case
/// of some builds alone and is left out, so a citation of it finds no case.
///
/// # Errors
///
/// A sentence that says what the reader does not read: a text with no table or with two, a
/// declaration with no array behind its `=`, an entry that is no tuple, and a first part that
/// is neither such a literal nor such a constant's name. No case is taken from a table with
/// such an entry.
pub(crate) fn table_cases(text: &str) -> Result<Vec<String>, String> {
    let masked = code(text);
    let mut tables = TABLE.find_iter(&masked);
    let (Some(table), None) = (tables.next(), tables.next()) else {
        return Err("declares no one table `const CASES`".to_owned());
    };
    // The array stands behind the `=` that follows the type, outside the type's own brackets.
    let mut depth = 0_usize;
    let assigned = masked
        .bytes()
        .enumerate()
        .skip(table.end())
        .find(|&(_, byte)| {
            depth += usize::from(matches!(byte, b'(' | b'[' | b'{'));
            depth = depth.saturating_sub(usize::from(matches!(byte, b')' | b']' | b'}')));
            depth == 0 && matches!(byte, b'=' | b';')
        });
    let unread = || "declares a table `const CASES` that is no array of tuples".to_owned();
    let Some((assign, b'=')) = assigned else {
        return Err(unread());
    };
    let open = assign + 1 + masked[assign + 1..].len() - masked[assign + 1..].trim_start().len();
    if masked.as_bytes().get(open) != Some(&b'[') {
        return Err(unread());
    }
    let end = group_end(&masked, open).ok_or_else(unread)?;
    let mut cases = Vec::new();
    for (from, to) in parts(&masked, open + 1, end - 1) {
        let entry = masked[from..to].trim_start();
        let from = to - entry.len();
        if entry.starts_with('#') {
            continue;
        }
        let closed = group_end(&masked, from).filter(|_| entry.starts_with('('));
        let Some(closed) = closed.filter(|&closed| masked[closed..to].trim().is_empty()) else {
            return Err(unread());
        };
        let Some(&(start, stop)) = parts(&masked, from + 1, closed - 1).first() else {
            return Err(unread());
        };
        let name = text[start..stop].trim();
        let case = literal(name).or_else(|| {
            NAME.is_match(name)
                .then(|| constant(text, &masked, name))
                .flatten()
        });
        let Some(case) = case else {
            return Err(format!(
                "names a case of its table `const CASES` by `{name}`, which is neither a \
                 string literal with no escape nor a string constant of the file"
            ));
        };
        cases.push(case.to_owned());
    }
    Ok(cases)
}

#[cfg(test)]
mod tests {
    use super::table_cases;

    const TABLE: &str = concat!(
        "mod cases {\n",
        "    // (\"in::a_comment\", f),\n",
        "    const NOTE: &str = \"in::another_constant\";\n",
        "    const LATE: &str = \"late::by_a_constant\";\n",
        "    pub(super) const CASES: [Case; 4 + cfg!(extra) as usize] = [\n",
        "        (\"first::case\", first),\n",
        "        (\n            r#\"raw::case\"#,\n            crate::deep::raw,\n        ),\n",
        "        (LATE, late),\n",
        "        (\"with::a(paren, and a comma\", f),\n",
        "        #[cfg(extra)]\n        (extra::NAME, extra::runs),\n",
        "    ];\n",
        "    fn first() { let _ = \"in::a_function\"; }\n",
        "}\n",
    );

    /// A case is an entry of the table: the first part of a tuple of the array, as a literal or
    /// as a string constant of the file. The same spelling in a comment, in another constant
    /// or in a function is no case, and neither is an entry behind an attribute.
    #[test]
    fn the_table_gives_the_first_part_of_each_tuple_of_its_array() {
        let cases = table_cases(TABLE).unwrap();
        let expected = [
            "first::case",
            "raw::case",
            "late::by_a_constant",
            "with::a(paren, and a comma",
        ];
        assert_eq!(cases, expected);
    }

    /// A table the reader does not read whole gives no case: a first part that is a path or a
    /// literal with an escape, an entry that is no tuple, a table that is no array, and a text
    /// with no table or with two.
    #[test]
    fn a_table_with_an_entry_the_reader_does_not_read_gives_no_case() {
        let table = |entries: &str| format!("const CASES: [Case; 2] = [{entries}];\n");
        for entries in [
            "(\"a::b\", f), (other::NAME, g)",
            "(\"a::b\", f), (\"c\\u{3a}:d\", g)",
            "(\"a::b\", f), g",
            "(\"a::b\", f), (MISSING, g)",
            "(\"a::b\", f), (concat!(\"c\", \"::d\"), g)",
        ] {
            assert!(table_cases(&table(entries)).is_err(), "{entries}");
        }
        let twice = "const TWICE: &str = \"a\";\nconst TWICE: &str = \"b\";\n";
        let named = format!("{twice}{}", table("(TWICE, f)"));
        assert!(table_cases(&named).is_err());
        for text in [
            "",
            "const CASES: usize = 2;\n",
            "const CASES: [Case; 0];\n",
            "const CASES: [Case; 1] = build();\n",
            &format!("{}{}", table("(\"a\", f)"), table("(\"a\", f)")),
        ] {
            assert!(table_cases(text).is_err(), "{text}");
        }
        assert_eq!(table_cases(&table("")), Ok(Vec::new()));
        assert_eq!(table_cases(&table("(\"a::b\", f),")).unwrap(), ["a::b"]);
    }
}
