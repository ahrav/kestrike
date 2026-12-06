use super::{
    EXTERNAL, Kind, Members, Op, Site, SourceRefusal, Table, direct_entries, fence_calls,
    lexed_alike, line_of, ordered_sites, read,
};
use crate::rust_tokens;

const FILL: &str = "crates/kestrike/src/storage/fill.rs";
const GRACE: &str = "crates/kestrike/src/storage/grace.rs";
const CREDIT: &str = "crates/kestrike/src/storage/credit.rs";
const SEQUENCE: &str = "crates/kestrike/src/index/sequence.rs";

/// A planted source and the sites its reading holds, each as (line, the production text the site spans,
/// its variant or `fence`, its op). The first column names the case whose planted source the row takes,
/// or the code check the row exercises.
type SiteRow = (
    &'static str,
    &'static str,
    &'static str,
    &'static [(usize, &'static str, &'static str, &'static str)],
);

/// A planted source and the defects its reading holds, in order.
type DefectRow = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);

type RefusedRow = (&'static str, &'static str, &'static str, usize);

fn sites(scanned: &str) -> Vec<Site> {
    let tokens = crate::rust_tokens::read(scanned).expect("the planted text is Rust");
    let table = Table {
        source: scanned,
        production: scanned,
        tokens: &tokens,
    };
    ordered_sites(table, &fence_calls(table).found, "", &[]).0
}

fn ordering_ops(scanned: &str) -> Vec<(&'static str, Op)> {
    sites(scanned)
        .iter()
        .map(|site| match site.kind() {
            Kind::Ordering { strength, op } => (strength.name(), op),
            Kind::Fence { .. } => ("fence", Op::Unread),
        })
        .collect()
}

fn described(text: &str, production: &str, found: &[Site]) -> Vec<(usize, String, String, String)> {
    found
        .iter()
        .map(|site| {
            let name = match site.kind() {
                Kind::Ordering { strength, .. } => strength.name(),
                Kind::Fence { .. } => "fence",
            };
            (
                line_of(text, site.start()),
                production[site.start()..site.end()].to_owned(),
                name.to_owned(),
                site.op_name().to_owned(),
            )
        })
        .collect()
}

/// An ordering passed to an associated function through a path is no method argument, so its op is
/// unread.
#[test]
fn a_path_call_compare_exchange_ordering_is_no_read_op() {
    let scanned = "AtomicU64::compare_exchange(&s, 0, 1, Ordering::SeqCst, Ordering::Acquire)";
    assert_eq!(
        ordering_ops(scanned),
        [("SeqCst", Op::Unread), ("Acquire", Op::Unread)]
    );
}

#[test]
fn the_matcher_reads_each_compare_exchange_ordering_by_position() {
    let cases: [(&str, &[(&str, Op)]); 5] = [
        (
            "s.compare_exchange(0,1,Ordering::Release,Ordering::Acquire)",
            &[("Release", Op::Rmw), ("Acquire", Op::Load)],
        ),
        (
            "s.fetch_update(Ordering::SeqCst, Ordering::SeqCst, f)",
            &[("SeqCst", Op::Rmw), ("SeqCst", Op::Load)],
        ),
        (
            "s.compare_exchange(word, word | BIT, Ordering::SeqCst, Ordering::Acquire)",
            &[("SeqCst", Op::Rmw), ("Acquire", Op::Load)],
        ),
        (
            "s.compare_exchange_weak(0, 1, Ordering::SeqCst, Ordering::Acquire)",
            &[("SeqCst", Op::Rmw), ("Acquire", Op::Load)],
        ),
        ("s.swap(1, Ordering::AcqRel)", &[("AcqRel", Op::Rmw)]),
    ];
    for (scanned, expected) in cases {
        assert_eq!(ordering_ops(scanned), expected, "{scanned}");
    }
}

/// A `<` or `>` outside brackets in an earlier argument may be a generic argument list whose commas the
/// count would take for argument separators, so neither ordering's op is read.
#[test]
fn an_earlier_operand_with_angle_brackets_leaves_a_compare_exchange_ordering_unread() {
    for method in ["compare_exchange", "compare_exchange_weak"] {
        for operand in ["pack::<A, B>(x)", "a < b"] {
            let scanned = format!("s.{method}({operand}, 1, Ordering::SeqCst, Ordering::Acquire)");
            assert_eq!(
                ordering_ops(&scanned),
                [("SeqCst", Op::Unread), ("Acquire", Op::Unread)],
                "{scanned}"
            );
        }
    }
}

#[test]
fn each_planted_source_reads_its_recorded_sites() {
    for &(case, path, source, expected) in SITE_ROWS {
        let reading = read(path, source, EXTERNAL);
        assert_eq!(reading.refusal(), None, "{case}: {source:?}");
        let expected: Vec<(usize, String, String, String)> = expected
            .iter()
            .map(|&(line, token, name, op)| {
                (line, token.to_owned(), name.to_owned(), op.to_owned())
            })
            .collect();
        assert_eq!(
            described(source, reading.production(), reading.sites()),
            expected,
            "{case}: {source:?}"
        );
    }
}

#[test]
fn each_planted_source_reads_its_recorded_defects() {
    for &(case, path, source, expected) in DEFECT_ROWS {
        let reading = read(path, source, EXTERNAL);
        assert_eq!(reading.refusal(), None, "{case}: {source:?}");
        assert_eq!(reading.defects(), expected, "{case}: {source:?}");
    }
}

#[test]
fn each_planted_source_that_is_no_rust_is_refused_whole() {
    for &(case, path, source, line) in REFUSED_ROWS {
        let reading = read(path, source, EXTERNAL);
        let refusal = reading.refusal().map(|refusal| refusal.line());
        assert_eq!(
            reading.refusal(),
            rust_tokens::read(source)
                .err()
                .map(SourceRefusal::Tokens)
                .as_ref(),
            "{case}"
        );
        assert_eq!(
            (reading.sites(), reading.defects(), refusal),
            (&[][..], &[][..], Some(line)),
            "{case}: {source:?}"
        );
    }
}

#[test]
fn a_scoped_file_the_two_readings_lex_apart_is_refused_whole() {
    let live = "pub fn live(s: &AtomicU64) -> u64 {\n    s.load(Ordering::Acquire)\n}\n";
    let probe = |literal: &str, tail: &str| {
        format!(
            "#[cfg(test)]\nfn probe() {{\n    let _ = stringify!({literal});\n}}\n{live}// */ {tail}\n"
        )
    };
    let shebang = |first: &str| {
        format!(
            "#!{first}\nconst NOTE: &str = \"*/ #[cfg(test)] fn probe() {{\";\n{live}const END: &str = \"}}\"; // \"\n"
        )
    };
    let keep = |literals: &str| {
        format!(
            "macro_rules! keep {{\n    ($a:literal # $b:literal [$($m:tt)*] $($rest:tt)*) => {{ $($rest)* }};\n}}\nkeep!({literals}[cfg(test)] fn live() {{ std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst); }});\n"
        )
    };
    let cases = [
        (probe("\"a\"r\"\\\" /* \"", "); }"), Some(3), 0),
        (probe("\"a\" r\"\\\" /* \"", "); }"), None, 0),
        (probe("r#x\u{301}r\"\\\" /* \"", "}"), Some(3), 0),
        (probe("r#xr\"\\\" /* \"", "}"), None, 1),
        (shebang("/*"), Some(2), 0),
        (shebang("/ *"), None, 1),
        (format!("#!/*\n{live}"), Some(2), 0),
        (format!("#!/*\n{live}// */\n"), Some(2), 0),
        (format!("#! #[cfg(test)]\n{live}"), Some(1), 0),
        (format!("#!/*\n// */ #[cfg(test)]\n{live}"), Some(1), 0),
        (format!("#!/*\n/// */ #[cfg(test)]\n{live}"), Some(1), 0),
        (format!("#!/usr/bin/env run\n{live}"), None, 1),
        (
            format!("fn stray() {{\n    let _ = stringify!(\"a\"r\"b\");\n}}\n{live}"),
            Some(2),
            0,
        ),
        (
            format!("fn stray() {{\n    let _ = stringify!(\"a\" r\"b\");\n}}\n{live}"),
            None,
            1,
        ),
        (format!("#!/usr/bin/env \"arg\"\n{live}"), Some(1), 0),
        (
            format!("fn stray() {{\n    let _ = stringify!(\"a\"r#r#\"x\"y\"#);\n}}\n{live}"),
            Some(2),
            0,
        ),
        (
            format!("fn stray() {{\n    let _ = stringify!(\"a\"r# r#\"x\"y\"#);\n}}\n{live}"),
            None,
            1,
        ),
        (format!("\u{feff}#! #[cfg(test)]\n{live}"), Some(1), 0),
        (format!("\u{feff}#!/usr/bin/env run\n{live}"), None, 1),
        (
            format!("#![allow(unused)] #[cfg(test)]\nfn probe() {{}}\n{live}"),
            None,
            1,
        ),
        (
            format!("#!/usr/bin/env run\n#[cfg(test)]\nfn probe() {{}}\n{live}"),
            None,
            1,
        ),
        (format!("#!m!(#[cfg(test)] {{ ))\n{live}"), Some(1), 0),
        (
            format!(
                "#! #[cfg(test)]\nfn stray() {{\n    let _ = stringify!(\"a\"r\"b\");\n}}\n{live}"
            ),
            Some(1),
            0,
        ),
        (
            format!(
                "#!/usr/bin/env run\nfn stray() {{\n    let _ = stringify!(\"a\"r\"b\");\n}}\n{live}"
            ),
            Some(3),
            0,
        ),
        (keep("\"a\"r#r#\"abc\"#"), Some(4), 0),
        (keep("\"a\"r# r#\"abc\"#"), None, 1),
        (
            format!(
                "#!m!(#[cfg(test)] {{ ))\nfn stray() {{\n    let _ = stringify!(\"a\"r\"b\");\n}}\n{live}"
            ),
            Some(1),
            0,
        ),
    ];
    for (text, line, sites) in cases {
        let reading = read(FILL, &text, EXTERNAL);
        assert!(rust_tokens::read(&text).is_ok(), "{text:?}");
        let refusal = line.map(|line| SourceRefusal::Apart { line });
        assert_eq!(
            (reading.refusal(), reading.sites().len(), reading.defects()),
            (refusal.as_ref(), sites, &[][..]),
            "{text:?}"
        );
    }
    for (text, alike) in [
        ("#! #[cfg(test)]\nmod hidden;\n", Err(1)),
        ("#!/usr/bin/env run\nmod hidden;\n", Ok(())),
    ] {
        let tokens = rust_tokens::read(text).expect("the planted text is Rust");
        assert_eq!(lexed_alike(text, &tokens), alike, "{text:?}");
    }
    assert_eq!(
        SourceRefusal::Apart { line: 3 }.to_string(),
        "the token reader and the test-only reading lex this file differently"
    );
}

#[test]
fn a_refused_text_keeps_its_two_texts() {
    let text = "fn live() {} // \"n\"\nconst S: &str = \"x\";\n#[cfg(test)]\nfn probe() {\u{a0}}\n";
    let reading = read(FILL, text, EXTERNAL);
    assert_eq!(
        (reading.production(), reading.scanned()),
        (
            "fn live() {} // \"n\"\nconst S: &str = \"x\";\n            \n               \n",
            "fn live() {}       \nconst S: &str =    ;\n            \n               \n"
        )
    );
    assert_eq!(reading.refusal().map(|refusal| refusal.line()), Some(4));
    assert_eq!(
        reading.refusal(),
        rust_tokens::read(text)
            .err()
            .map(SourceRefusal::Tokens)
            .as_ref()
    );
    assert_eq!((reading.sites(), reading.defects()), (&[][..], &[][..]));
    let rust = read(FILL, &text.replace('\u{a0}', " "), EXTERNAL);
    assert_eq!(rust.refusal(), None);
}

/// Each row gives the call, its expected sites and its expected defects; each site gives the line, the
/// spanned text and the op's name.
type AngleRow = (
    &'static str,
    &'static [(usize, &'static str, &'static str)],
    &'static [&'static str],
);

pub(in crate::orderings) fn read_sites(
    path: &str,
    text: &str,
) -> (Vec<(usize, String, &'static str)>, Vec<String>) {
    let reading = read(path, text, EXTERNAL);
    assert_eq!(reading.refusal(), None, "{text:?}");
    let found = reading
        .sites()
        .iter()
        .map(|site| {
            (
                line_of(text, site.start()),
                text[site.start()..site.end()].to_owned(),
                site.op_name(),
            )
        })
        .collect();
    (found, reading.defects().to_vec())
}

#[test]
fn each_angle_row_reads_its_sites_and_defects() {
    assert_rows(ANGLE_ROWS);
}

#[test]
fn each_fence_row_reads_its_sites_and_defects() {
    assert_rows(FENCE_ROWS);
}

/// The constant reads `unread` where a fragment stands in the level of the atomic call that mentions
/// it or in the call's generic arguments. A mention in a call that holds only written tokens gives
/// the call's op.
#[test]
fn a_mention_beside_a_fragment_is_unread() {
    for (call, op) in [
        ("x.store(v as $t, S::N);", "unread"),
        ("x.store(v as u64, S::N);", "store"),
        (
            "x.compare_exchange($a, $b, S::N, Ordering::Relaxed);",
            "unread",
        ),
        ("x.store(S::N as $t, v);", "unread"),
        ("x.store::<$($t)*>(v, S::N);", "unread"),
        ("x.store::<u64>(v, S::N);", "store"),
    ] {
        let text = format!(
            "const N: Ordering = Ordering::Release;\nfn f(x: &A, v: u64) {{\n    {call}\n}}\n"
        );
        let sites = read_sites(FILL, &text).0;
        assert_eq!(
            sites.first(),
            Some(&(1, "Ordering::Release".to_owned(), op)),
            "{call}"
        );
    }
}

/// Each unplaced mention stands in a `store` call, so only its fragment keeps the constant from
/// reading `store` with the placed mention. The matcher treats an integer literal after `$` as a
/// literal, so it skips `S::$1` when collecting constant mentions.
#[test]
fn a_placed_mention_beside_an_unplaced_one_leaves_its_constant_unread() {
    for (second, op) in [
        ("x.store(w as $t, S::N);", "unread"),
        ("x.store::<$($t)*>(w, S::N);", "unread"),
        ("x.store(w, S::N);", "store"),
        ("let _ = stringify!(S::$1);", "store"),
        ("let _ = stringify!(S::$ 1);", "store"),
        ("let _ = stringify!(S::$n);", "unread"),
        (
            "macro_rules! discard { (S::$field:ident) => { () }; }",
            "store",
        ),
        (
            "macro_rules! build { ($field:ident) => { S::$field }; }",
            "unread",
        ),
        (
            "macro_rules! two { (S::$a:ident) => { () }; (S::$b:ident, $c:expr) => { () }; }",
            "store",
        ),
        (
            "macro_rules! pick { ($n:ident) => { relay!({ (S::$n) => () }) }; }",
            "unread",
        ),
        (
            "macro_rules! compare { ($seed:expr) => {{ let _ = $seed; 0 > ::core::primitive::u64::N }}; }",
            "store",
        ),
        (
            "macro_rules! compare { ($seed:expr) => {{ let _ = $seed + 0 > ::core::primitive::u64::N; }}; }",
            "unread",
        ),
        (
            "macro_rules! compare { ($seed:expr) => {{ let _ = 1 < $seed; 0 > ::core::primitive::u64::N }}; }",
            "store",
        ),
    ] {
        let text = format!(
            "const N: Ordering = Ordering::Release;\nfn f(x: &A, v: u64) {{\n    x.store(v, S::N);\n    {second}\n}}\n"
        );
        let sites = read_sites(FILL, &text).0;
        assert_eq!(
            sites.first(),
            Some(&(1, "Ordering::Release".to_owned(), op)),
            "{second}"
        );
    }
}

/// A path that a macro fragment builds may expand to a mention of a strength constant in a call of
/// another op, so `$any::NAME` leaves the constant `NAME` unread, and `S::$any` and `$any::$any`
/// leave every constant unread. A written mention behind a fragment receiver keeps its call's op,
/// and the matcher ignores `$crate::NAME` when collecting constant mentions.
#[test]
fn a_mention_a_fragment_builds_leaves_its_constant_unread() {
    for (body, op) in [
        ("$a.load($s::KEY)", "unread"),
        ("$a.load(S::$n)", "unread"),
        ("$a.load($s::$n)", "unread"),
        ("$a.load($($q)?::KEY)", "unread"),
        ("$a.load(<$s>::KEY)", "unread"),
        ("$a.load(T::KEY)", "store"),
        ("$a.load($r T::KEY)", "store"),
        ("{ $r T::KEY }", "store"),
        ("$a.load($r as types::KEY)", "store"),
        ("$a.load($($q),+::KEY)", "unread"),
        ("$a.load($s::T::KEY)", "unread"),
        ("$a.load(T::$s::KEY)", "unread"),
        ("$a.load(<T>::KEY)", "store"),
        ("$a.store(1, S::KEY)", "store"),
        ("$a.load($crate::KEY)", "store"),
        ("$a.load($s::OTHER)", "store"),
    ] {
        let text = format!(
            "const KEY: Ordering = Ordering::SeqCst;\nfn put(x: &A, v: u64) {{\n    x.store(v, S::KEY);\n}}\nmacro_rules! other {{\n    ($s:ident, $n:ident, $a:expr, $r:tt $(, $q:ident)?) => {{\n        {body}\n    }};\n}}\nfn get(x: &A) {{\n    other!(S, KEY, x, &, S);\n}}\n"
        );
        let sites = read_sites(FILL, &text).0;
        assert_eq!(
            sites.first(),
            Some(&(1, "Ordering::SeqCst".to_owned(), op)),
            "{body}"
        );
    }
}

fn assert_rows(rows: &[AngleRow]) {
    for &(call, sites, defects) in rows {
        let text = format!("fn f(x: &A, s: &A, v: u64) {{\n    {call}\n}}\n");
        let expected: Vec<(usize, String, &str)> = sites
            .iter()
            .map(|&(line, token, op)| (line, token.to_owned(), op))
            .collect();
        let line = 2 + call.matches('\n').count();
        let defects: Vec<String> = defects
            .iter()
            .map(|defect| format!("{FILL}:{line}: {defect}"))
            .collect();
        assert_eq!(read_sites(FILL, &text), (expected, defects), "{call}");
    }
}

fn walked_arguments(text: &str) -> usize {
    let tokens = rust_tokens::read(text).expect("the text is Rust");
    let group = tokens
        .entries()
        .iter()
        .position(|entry| matches!(entry.kind(), rust_tokens::Kind::Group { .. }))
        .expect("the call's group");
    let members = Members::new(text, direct_entries(&tokens, Some(group)));
    members.walk().arguments.len()
}

/// The `$` prefix makes `in` a metavariable name even though `in` is a keyword. After `$in`, the
/// walk treats the following `<` or `|` as an operator and splits the arguments at the comma. Behind
/// the keyword `in` an operand starts, the `<` opens a list or the `|` a closure's parameters, and
/// the comma stays inside.
#[test]
fn the_walk_starts_no_operand_behind_a_metavariable_named_by_a_keyword() {
    for tail in ["< n < m, $v >> ::e", "| b, c | d"] {
        assert_eq!(
            (
                walked_arguments(&format!("f(a as u64 + $in {tail})")),
                walked_arguments(&format!("f(a as u64 + in {tail})"))
            ),
            (2, 1),
            "{tail}"
        );
    }
}

/// An operand starts behind an attribute, so a pair of bars there holds a closure's parameters and
/// their comma; after a lone bar, the comma separates arguments.
#[test]
fn the_walk_pairs_a_closure_s_bars_behind_an_attribute() {
    for (text, arguments) in [
        ("f(v, a as Word<u8> #[a] |a, b| c)", 2),
        ("f(a as fn() -> ! #[a] |a, b| c)", 1),
        ("f(a as Word<u8> #[a] |a, b)", 2),
        ("f(#[cfg(all())] #[allow(unused)] |a, b| a + b, 1)", 2),
    ] {
        assert_eq!(walked_arguments(text), arguments, "{text}");
    }
}

/// A `$` and a name with `::` behind it are a segment of a cast's type, so the list of the path
/// behind them holds its comma. With no `::` the fragment ends the read of the type, and the comma
/// in the list separates arguments.
#[test]
fn the_walk_reads_a_fragment_with_a_path_separator_behind_it_as_a_segment() {
    for (text, arguments) in [
        ("f(v as &$lt ::core::result::Result<u8, u16>, w)", 2),
        ("f(v as &$lt Result<u8, u16>, w)", 3),
    ] {
        assert_eq!(walked_arguments(text), arguments, "{text}");
    }
}

/// A text with no source reads as two empty texts, no site and no defect.
#[test]
fn an_empty_text_reads_as_nothing() {
    let reading = read(FILL, "", EXTERNAL);
    assert_eq!(reading.refusal(), None);
    assert_eq!(
        (
            reading.production(),
            reading.scanned(),
            reading.sites().len()
        ),
        ("", "", 0)
    );
    assert!(reading.defects().is_empty());
}

/// A fence call's site records the offset of its opening bracket, and the ordering passed directly to it
/// belongs to the fence.
#[test]
fn a_fence_call_holds_its_opening_bracket_and_its_direct_ordering() {
    let text = "fn f() { std::sync::atomic::fence(Ordering::SeqCst); }";
    let found: Vec<(usize, usize, Kind)> = read(FILL, text, EXTERNAL)
        .sites()
        .iter()
        .map(|site| (site.start(), site.end(), site.kind()))
        .collect();
    assert_eq!(found, [(9, 52, Kind::Fence { open: 33 })]);
}

/// A strength constant with no `S::NAME` mention takes its op from the pin `read` is given for the file
/// and the constant's name, and is unread without one.
#[test]
fn a_strength_constant_takes_its_op_from_the_pin_it_is_given() {
    let text =
        "impl Strength for Sequential {\n    const RELOAD: Ordering = Ordering::SeqCst;\n}\n";
    let ops = |path: &str, pins: &[super::Pin]| -> Vec<&'static str> {
        read(path, text, pins)
            .sites()
            .iter()
            .map(Site::op_name)
            .collect()
    };
    assert_eq!(ops(CREDIT, EXTERNAL), ["load"]);
    assert_eq!(ops(CREDIT, &[]), ["unread"]);
    assert_eq!(ops(FILL, &[(FILL, "RELOAD", Op::Store)]), ["store"]);
    assert_eq!(ops(FILL, &[(FILL, "OTHER", Op::Store)]), ["unread"]);
}

/// A pin matches a constant if their names match exactly, or become identical ASCII strings when
/// U+212A, whose NFC form is `K`, reads as `K` in the declaration and in the pin. If either name
/// contains another character outside ASCII, the reader requires an exact match.
#[test]
fn a_pin_names_a_constant_under_the_fold_of_both_names() {
    for (declared, pinned, op) in [
        ("KEY", "KEY", "store"),
        ("KEY", "\u{212a}EY", "store"),
        ("\u{212a}EY", "KEY", "store"),
        ("\u{212a}EY", "\u{212a}EY", "store"),
        ("\u{212a}EYK", "KEY\u{212a}", "store"),
        ("KEY", "XEY", "unread"),
        ("CAF\u{c9}", "CAF\u{c9}", "store"),
        ("CAF\u{c9}", "CAFE\u{301}", "unread"),
        ("CAF\u{c9}", "CAFE", "unread"),
        ("CAF\u{c9}K", "CAF\u{c9}K", "store"),
        ("CAF\u{c9}K", "CAF\u{c9}\u{212a}", "unread"),
        ("CAF\u{c9}\u{212a}", "CAF\u{c9}K", "unread"),
        ("CAF\u{c9}\u{212a}", "CAF\u{c9}\u{212a}", "store"),
    ] {
        let text = format!(
            "impl Strength for Sequential {{\n    const {declared}: Ordering = Ordering::SeqCst;\n}}\n"
        );
        let reading = read(FILL, &text, &[(FILL, pinned, Op::Store)]);
        let ops: Vec<&str> = reading.sites().iter().map(Site::op_name).collect();
        assert_eq!(
            ops,
            [op],
            "{} pinned as {}",
            declared.escape_default(),
            pinned.escape_default()
        );
    }
}

/// If two pins name the same constant in the same file and their ops differ, the reader reports
/// `unread` in either pin order.
#[test]
fn pins_that_name_one_constant_give_their_op_where_they_agree() {
    let text = "impl Strength for Sequential {\n    const KEY: Ordering = Ordering::SeqCst;\n}\n";
    let ops = |pins: &[super::Pin]| -> Vec<&'static str> {
        read(FILL, text, pins)
            .sites()
            .iter()
            .map(Site::op_name)
            .collect()
    };
    let (plain, kelvin) = ((FILL, "KEY", Op::Load), (FILL, "\u{212a}EY", Op::Store));
    assert_eq!(ops(&[plain, kelvin]), ["unread"]);
    assert_eq!(ops(&[kelvin, plain]), ["unread"]);
    assert_eq!(ops(&[plain, (FILL, "\u{212a}EY", Op::Load)]), ["load"]);
    assert_eq!(ops(&[plain, (CREDIT, "\u{212a}EY", Op::Store)]), ["load"]);
    assert_eq!(ops(&[plain, (FILL, "XEY", Op::Store)]), ["load"]);
}

#[test]
fn a_reading_returns_its_production_and_scanned_texts() {
    let text = "fn live(a: &AtomicU64) -> u64 { a.load(Ordering::Acquire) } // \"note\"\nconst S: &str = \"x\";\n#[cfg(test)]\nfn probe() {}\n";
    let reading = read(FILL, text, EXTERNAL);
    assert_eq!(
        reading.production(),
        "fn live(a: &AtomicU64) -> u64 { a.load(Ordering::Acquire) } // \"note\"\nconst S: &str = \"x\";\n            \n             \n"
    );
    assert_eq!(
        reading.scanned(),
        "fn live(a: &AtomicU64) -> u64 { a.load(Ordering::Acquire) }          \nconst S: &str =    ;\n            \n             \n"
    );
}

#[test]
fn each_repeated_ordering_token_takes_the_span_of_its_own_occurrence() {
    let spans: Vec<(usize, usize, Op)> =
        sites("s.fetch_update(Ordering::SeqCst, Ordering::SeqCst, f)")
            .iter()
            .map(|site| match site.kind() {
                Kind::Ordering { op, .. } => (site.start(), site.end(), op),
                Kind::Fence { .. } => (site.start(), site.end(), Op::Unread),
            })
            .collect();
    assert_eq!(spans, [(15, 31, Op::Rmw), (33, 49, Op::Load)]);
}

#[test]
fn a_name_longer_than_any_compiled_pattern_reads_as_a_shorter_one_does() {
    let name = "A".repeat(1 << 20);
    let constant = format!(
        "impl Strength for Sequential {{\n    const {name}: Ordering = Ordering::SeqCst;\n}}\n"
    );
    let ops: Vec<&str> = read(FILL, &constant, EXTERNAL)
        .sites()
        .iter()
        .map(Site::op_name)
        .collect();
    assert_eq!(ops, ["unread"]);
    let forwarder = format!(
        "macro_rules! {name} {{\n    ($s:ty, $fence:path) => {{\n        $fence(Ordering::SeqCst)\n    }};\n}}\n"
    );
    assert_eq!(
        read(FILL, &forwarder, EXTERNAL).defects(),
        [format!(
            "crates/kestrike/src/storage/fill.rs: {name}! holds a $fence call, and 0 of its 0 production \
             invocations pass std::sync::atomic::fence"
        )]
    );
}

const NBSP: &str = "\u{a0}";

#[test]
fn a_gap_of_any_length_is_refused_as_no_break_spaces_and_read_as_a_comment() {
    let method = |spaces: usize| {
        format!(
            "pub(crate) fn peek(state: &AtomicU64) -> u64 {{\n    state.load{}(Ordering::Acquire)\n}}\n",
            NBSP.repeat(spaces)
        )
    };
    let ops = |text: &str| -> Vec<&'static str> {
        let reading = read(FILL, text, EXTERNAL);
        assert_eq!(reading.refusal(), None, "{text:?}");
        reading.sites().iter().map(Site::op_name).collect()
    };
    let refused = |text: &str| {
        let reading = read(FILL, text, EXTERNAL);
        assert_eq!(
            reading.refusal(),
            rust_tokens::read(text)
                .err()
                .map(SourceRefusal::Tokens)
                .as_ref()
        );
        assert_eq!((reading.sites(), reading.defects()), (&[][..], &[][..]));
        reading.refusal().map(|refusal| refusal.line())
    };
    assert_eq!(
        refused(&method(195)),
        Some(2),
        "195 no-break spaces between a method's name and its group"
    );
    assert_eq!(
        refused(&method(196)),
        Some(2),
        "196 no-break spaces between a method's name and its group"
    );
    let definition = |spaces: usize| format!("fn{}fence() {{}}\n", NBSP.repeat(spaces));
    assert_eq!(
        refused(&definition(198)),
        Some(1),
        "198 no-break spaces between `fn` and a fence name"
    );
    assert_eq!(
        refused(&definition(199)),
        Some(1),
        "199 no-break spaces between `fn` and a fence name"
    );
    let call = |spaces: usize| {
        format!(
            "fn extra() {{\n    fence{}(Ordering::SeqCst);\n}}\n",
            NBSP.repeat(spaces)
        )
    };
    assert_eq!(
        refused(&call(199)),
        Some(2),
        "199 no-break spaces between a fence name and its group"
    );
    assert_eq!(
        refused(&call(200)),
        Some(2),
        "200 no-break spaces between a fence name and its group"
    );
    let commented = |count: usize| "\u{e9}".repeat(count);
    let method = |count: usize| {
        format!(
            "pub(crate) fn peek(state: &AtomicU64) -> u64 {{\n    state.load/*{}*/(Ordering::Acquire)\n}}\n",
            commented(count)
        )
    };
    assert_eq!(
        ops(&method(191)),
        ["load"],
        "a comment of 191 code points between a method's name and its group"
    );
    assert_eq!(ops(&method(192)), ["load"]);
    let definition = |count: usize| format!("fn/*{}*/fence() {{}}\n", commented(count));
    assert_eq!(ops(&definition(194)), Vec::<&str>::new());
    assert_eq!(ops(&definition(195)), Vec::<&str>::new());
    let call = |count: usize| {
        format!(
            "fn extra() {{\n    fence/*{}*/(Ordering::SeqCst);\n}}\n",
            commented(count)
        )
    };
    let fenced = |count: usize| {
        let text = call(count);
        let reading = read(FILL, &text, EXTERNAL);
        assert_eq!(reading.refusal(), None);
        let planted = format!("fence/*{}*/(Ordering::SeqCst);", commented(count));
        let start = text.find(&planted).expect("the call is planted");
        let open = start + planted.find("*/(").expect("the comment ends") + 2;
        let found: Vec<(usize, usize, Kind)> = reading
            .sites()
            .iter()
            .map(|site| (site.start(), site.end(), site.kind()))
            .collect();
        assert_eq!(
            (found, reading.defects()),
            (
                vec![(start, start + planted.len(), Kind::Fence { open })],
                &[][..]
            ),
            "{count}"
        );
    };
    fenced(195);
    fenced(196);
}

#[rustfmt::skip]
const SITE_ROWS: &[SiteRow] = &[
    ("a_new_acquire_load_without_a_row_is_refused_by_file_and_token", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.load(Ordering::Acquire)\n}\n", &[(2, "Ordering::Acquire", "Acquire", "load")]),
    ("a_new_acquire_load_without_a_row_is_refused_by_file_and_token", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.store(1, Ordering::Release)\n}\n", &[(2, "Ordering::Release", "Release", "store")]),
    ("a_new_acquire_load_without_a_row_is_refused_by_file_and_token", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.fetch_or(1, Ordering::AcqRel)\n}\n", &[(2, "Ordering::AcqRel", "AcqRel", "rmw")]),
    ("a_new_acquire_load_without_a_row_is_refused_by_file_and_token", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    apply(Ordering::SeqCst)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a_new_acquire_load_without_a_row_is_refused_by_file_and_token", FILL, "pub(crate) fn peek(state: &AtomicU64, #[cfg(test)] probe: u8) -> u64 {\n    state.load(Ordering::Acquire)\n}\n", &[(2, "Ordering::Acquire", "Acquire", "load")]),
    ("a_new_acquire_load_without_a_row_is_refused_by_file_and_token", FILL, "pub(crate) fn peek<A, #[cfg(test)] B>(state: &AtomicU64) -> u64 {\n    state.load(Ordering::Acquire)\n}\n", &[(2, "Ordering::Acquire", "Acquire", "load")]),
    ("an_ordering_inside_a_comment_or_a_test_item_is_no_site", FILL, "// state.load(Ordering::Acquire)\n#[cfg(test)]\nfn peek(state: &AtomicU64) -> u64 {\n    state.load(Ordering::Acquire)\n}\n", &[]),
    ("a_site_after_a_test_only_element_is_a_site", FILL, "pub(crate) trait Planted<T: Bound<{ true }>, #[cfg(test)] U> {\n    fn peek(state: &AtomicU64) -> u64 {\n        state.load(Ordering::Acquire)\n    }\n}\n", &[(3, "Ordering::Acquire", "Acquire", "load")]),
    ("a_site_after_a_test_only_element_is_a_site", FILL, "fn ready(state: &AtomicU64, a: bool, b: bool, n: u64) -> bool {\n    match n {\n        0 => a || b,\n        #[cfg(test)]\n        1 => n < 2,\n        _ => state.load(Ordering::Acquire) == n,\n    }\n}\n", &[(6, "Ordering::Acquire", "Acquire", "load")]),
    ("a_site_after_a_test_only_element_is_a_site", FILL, "fn probe(state: &AtomicU64) -> S {\n    S { a: x || y, #[cfg(test)] probe: n < 2, live: state.load(Ordering::Acquire) }\n}\n", &[(2, "Ordering::Acquire", "Acquire", "load")]),
    ("a_new_fence_without_a_row_is_refused", FILL, "fn extra<W: FillWord>() {\n    std::sync::atomic::fence(Ordering::SeqCst);\n}\n", &[(2, "std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a_new_fence_without_a_row_is_refused", FILL, "fn extra<W: FillWord>() {\n    std::sync::atomic::compiler_fence(Ordering::Release);\n}\n", &[(2, "std::sync::atomic::compiler_fence(Ordering::Release);", "fence", "fence")]),
    ("a_new_fence_without_a_row_is_refused", FILL, "fn extra<W: FillWord>() {\n    ::std::sync::atomic::fence(Ordering::SeqCst);\n}\n", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a_new_fence_without_a_row_is_refused", FILL, "fn extra<W: FillWord>() {\n    <W as FillWord>::acquire_fence();\n}\n", &[(2, "<W as FillWord>::acquire_fence();", "fence", "fence")]),
    ("a_new_fence_without_a_row_is_refused", FILL, "fn extra<W: FillWord>() {\n    <W as Into<u8>>::acquire_fence();\n}\n", &[(2, "<W as Into<u8>>::acquire_fence();", "fence", "fence")]),
    ("a_new_fence_without_a_row_is_refused", FILL, "fn extra<W: FillWord>() {\n    W::fence_clear();\n}\n", &[(2, "W::fence_clear();", "fence", "fence")]),
    ("a_rooted_fence_row_deletes_the_whole_path", FILL, "fn extra() {\n    ::std::sync::atomic::fence(Ordering::SeqCst);\n}\n", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("an_ordering_nested_in_a_fence_named_call_is_its_own_site", FILL, "fn extra(state: &AtomicU64) {\n    record_fence_epoch(state.load(Ordering::Acquire));\n}\n", &[(2, "record_fence_epoch(state.load(Ordering::Acquire));", "fence", "fence"), (2, "Ordering::Acquire", "Acquire", "load")]),
    ("an_ordering_nested_in_a_fence_named_call_is_its_own_site", FILL, "fn extra(state: &AtomicU64) {\n    std::sync::atomic::fence(order_of(state.load(Ordering::Acquire)));\n}\n", &[(2, "std::sync::atomic::fence(order_of(state.load(Ordering::Acquire)));", "fence", "fence"), (2, "Ordering::Acquire", "Acquire", "load")]),
    ("a_hook_with_a_body_is_a_fence_site", GRACE, "trait Strength {\n    fn fence_pin() {\n        std::sync::atomic::fence(Ordering::SeqCst);\n    }\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(3, "std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence"), (7, "S::fence_pin();", "fence", "fence")]),
    ("a_hook_with_a_body_is_a_fence_site", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nimpl Strength for Sequential {\n    fn fence_pin() {\n        std::sync::atomic::fence(Ordering::SeqCst);\n    }\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(6, "std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence"), (10, "S::fence_pin();", "fence", "fence")]),
    ("a_hook_with_a_body_is_a_fence_site", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[]),
    ("a_hook_with_a_body_is_a_fence_site", GRACE, "fn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(2, "S::fence_pin();", "fence", "fence")]),
    ("a_hook_with_a_body_is_a_fence_site", GRACE, "trait Hooks {\n    fn fence_pin();\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(5, "S::fence_pin();", "fence", "fence")]),
    ("a_strength_constant_takes_its_op_from_the_code", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn visit<W: EraWord, S: Strength>(record: &W) -> u64 {\n    record.load(S::VISIT)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("a_strength_constant_takes_its_op_from_the_code", CREDIT, "impl Strength for Sequential {\n    const RELOAD: Ordering = Ordering::SeqCst;\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("a_strength_constant_takes_its_op_from_the_code", FILL, "impl Strength for Sequential {\n    const RELOAD: Ordering = Ordering::SeqCst;\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a_strength_constant_passed_to_two_ops_is_unread", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn visit<W: EraWord, S: Strength>(record: &W) -> u64 {\n    record.load(S::VISIT)\n}\nfn spare<W: EraWord, S: Strength>(record: &W) {\n    record.store(0, S::VISIT);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a_strength_constant_passed_to_two_ops_is_unread", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn visit<W: EraWord, S: Strength>(record: &W) -> u64 {\n    record.load(S::VISIT)\n}\nfn spare<W: EraWord, S: Strength>(record: &W) {\n    record.store(0, S :: VISIT);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a_site_whose_op_the_matcher_cannot_read_is_refused", CREDIT, "fn reset(map: &AtomicU64, bits: u64) {\n    let order = Ordering::SeqCst;\n    map.fetch_or(bits, order);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("the_text_of_a_test_only_element_after_its_first_block_is_a_stated_limit", GRACE, "pub(crate) fn unpin<W: EraWord>(record: &W) {\n    #[cfg(test)]\n    let _ = if skip() { 0 } else { record.store(INACTIVE, Ordering::Release); 1 };\n    record.store(INACTIVE, Ordering::Relaxed);\n}\n", &[(3, "Ordering::Release", "Release", "store")]),
    ("the_text_of_a_test_only_element_after_its_first_block_is_a_stated_limit", GRACE, "pub(crate) fn unpin<W: EraWord>(record: &W) {\n    #[cfg(test)]\n    for Probe { n } in probes() { record.store(INACTIVE, Ordering::Release); }\n    record.store(INACTIVE, Ordering::Relaxed);\n}\n", &[(3, "Ordering::Release", "Release", "store")]),
    ("a_test_only_element_the_matcher_cuts_is_refused", FILL, "with_probe!(; #[cfg(test)] B> fn extra(state: &AtomicU64) { state.load(Ordering::Acquire); });\n", &[(1, "Ordering::Acquire", "Acquire", "load")]),
    ("a_test_only_element_the_matcher_cuts_is_refused", GRACE, "impl Strength for Sequential {\n    #[cfg(not(test))]\n    const VISIT: Ordering = Ordering::Relaxed;\n    #[cfg(test)]\n    const VISIT: Ordering = if 1 > 0 {\n        const VISIT: Ordering = Ordering::SeqCst;\n        VISIT\n    } else {\n        Ordering::Relaxed\n    };\n}\n", &[]),
    ("a_test_only_element_the_matcher_cuts_is_refused", FILL, "pub(crate) fn observe<W: FillWord>(state: &W, next_serial: u64) -> Result<Record, Malformed> {\n    match next_serial {\n        #[cfg(test)]\n        0 | 1 => decode(state.load(Ordering::Acquire), next_serial),\n        _ => decode(state.load(Ordering::Relaxed), next_serial),\n    }\n}\n", &[]),
    ("a_test_only_element_the_matcher_cuts_is_refused", GRACE, "impl Strength for Sequential {\n    #[cfg(not(test))]\n    const VISIT: Ordering = Ordering::Relaxed;\n    #[cfg(test)]\n    const VISIT: Ordering = Ordering::SeqCst;\n}\n", &[]),
    ("ORDERING: a mark outside ASCII after it", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.load(Ordering::Acquire\u{301})\n}\n", &[]),
    ("FENCE: a mark outside ASCII after the name", FILL, "fn extra() {\n    std::sync::atomic::fence\u{301}(Ordering::SeqCst);\n}\n", &[(2, "std::sync::atomic::fence\u{301}(Ordering::SeqCst);", "fence", "fence")]),
    ("a hook's definition: a character other than white space after `fn`", GRACE, "trait Strength {\n    fn\u{301} fence_pin() {}\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(5, "S::fence_pin();", "fence", "fence")]),
    ("a hook's definition: a mark outside ASCII after the name", GRACE, "trait Strength {\n    fn fence_pin\u{301}() {}\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(5, "S::fence_pin();", "fence", "fence")]),
    ("a constant's `S::NAME`: a mark outside ASCII after it", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) -> u64 {\n    r.load(S::VISIT\u{301})\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("the callee's last character: a rooted path at column 0 after a line that ends in a word character", FILL, "fn extra() {\n    x\n::std::sync::atomic::fence(Ordering::SeqCst);\n}\n", &[(2, "x\n::std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("the callee's last character: a rooted path at column 0 after a line that ends in a mark outside ASCII", FILL, "fn extra() {\n    x\u{301}\n::std::sync::atomic::fence(Ordering::SeqCst);\n}\n", &[(2, "x\u{301}\n::std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("the callee's last character: a rooted path at column 0 after a line that ends in `;`", FILL, "fn extra() {\n    x;\n::std::sync::atomic::fence(Ordering::SeqCst);\n}\n", &[(3, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("FENCE_PATH: a path that ends in `::` and a newline", FILL, "fn extra() {\n    W::<u8>::\nfence(Ordering::SeqCst);\n}\n", &[(2, "W::<u8>::\nfence(Ordering::SeqCst);", "fence", "fence")]),
    ("FENCE_PATH: a path that ends in a word and a newline", FILL, "fn extra() {\n    <W>::x\nfence(Ordering::SeqCst);\n}\n", &[(3, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("FENCE_PATH: a callee word on the line before the name", FILL, "fn extra() {\n    y; foo\nfence(Ordering::SeqCst);\n}\n", &[(3, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("the callee's last character: a qualified path at column 0 after a line that ends in a word character", FILL, "fn extra<W: FillWord>() {\n    x\n<W>::acquire_fence();\n}\n", &[(3, "::acquire_fence();", "fence", "fence")]),
    ("the callee's last character: a qualified path at column 0 after a line that ends in `;`", FILL, "fn extra<W: FillWord>() {\n    x;\n<W>::acquire_fence();\n}\n", &[(3, "<W>::acquire_fence();", "fence", "fence")]),
    ("call_op: an earlier operand that holds `>` alone", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    s.compare_exchange(a > b, 1, Ordering::SeqCst, Ordering::Acquire)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread"), (2, "Ordering::Acquire", "Acquire", "unread")]),
    ("an inner cfg(test) attribute", FILL, "#![cfg(test)]\nfn peek(state: &AtomicU64) -> u64 {\n    state.load(Ordering::Acquire)\n}\n", &[(3, "Ordering::Acquire", "Acquire", "load")]),
    ("a_strength_constant_takes_its_op_from_the_code", CREDIT, "impl Strength for Sequential {\n    const OTHER: Ordering = Ordering::SeqCst;\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a fence path measured in code points of the source", FILL, "fn extra() {\n    std::/*\u{e9}*/sync::atomic::fence(Ordering::SeqCst);\n}\n", &[(2, "std::/*\u{e9}*/sync::atomic::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a raw final segment of a fence path", FILL, "fn extra() {\n    std::sync::atomic::r#fence(Ordering::SeqCst);\n}\n", &[(2, "std::sync::atomic::r#fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a raw intermediate segment of a fence path", FILL, "fn extra() {\n    std::r#sync::atomic::fence(Ordering::SeqCst);\n}\n", &[(2, "std::r#sync::atomic::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a raw fence definition", FILL, "fn r#fence() {}\n", &[]),
    ("a raw fence method call", FILL, "fn extra(x: &W) {\n    x.r#fence();\n}\n", &[]),
    ("a `$fence` call behind a path segment", FILL, "macro_rules! fwd {\n    ($s:ty, $fence:path) => {\n        x::$fence(Ordering::SeqCst)\n    };\n}\nfwd!(u8, settle);\n", &[(3, "x::$fence(Ordering::SeqCst)", "fence", "fence")]),
    ("a word and a space before a rooted fence path", FILL, "fn extra() -> u8 {\n    return ::std::sync::atomic::fence(Ordering::SeqCst);\n}\n", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a fence path at the window's edge: the path's first character 200 code points back", FILL, "fn extra() {\n    std::sync::atomic::                                                                                                                                                                                     fence(Ordering::SeqCst);\n}\n", &[(2, "std::sync::atomic::                                                                                                                                                                                     fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a fence path at the window's edge: the path's first character 201 code points back", FILL, "fn extra() {\n    std::sync::atomic::                                                                                                                                                                                      fence(Ordering::SeqCst);\n}\n", &[(2, "std::sync::atomic::                                                                                                                                                                                      fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a test-only item among a macro's tokens", FILL, "m!(#[cfg(test)] fn probe(state: &AtomicU64) -> u64 { state.load(Ordering::Acquire) });\n", &[]),
    ("call_op: an earlier operand with `,` and `<` inside brackets", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    s.compare_exchange(f(1, x < y), 2, Ordering::AcqRel, Ordering::Acquire)\n}\n", &[(2, "Ordering::AcqRel", "AcqRel", "rmw"), (2, "Ordering::Acquire", "Acquire", "load")]),
    ("call_op: a store whose value holds `<<`", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.store(1 << 2, Ordering::Release)\n}\n", &[(2, "Ordering::Release", "Release", "store")]),
    ("call_op: a fetch_add whose operand holds `<<`", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.fetch_add(1 << 2, Ordering::AcqRel)\n}\n", &[(2, "Ordering::AcqRel", "AcqRel", "rmw")]),
    ("call_op: a direct fetch_sub", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.fetch_sub(1, Ordering::Release)\n}\n", &[(2, "Ordering::Release", "Release", "rmw")]),
    ("a_strength_constant_takes_its_op_from_the_code", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn visit<W: EraWord, S: Strength>(record: &W) {\n    record.load(S::VISIT);\n    record.load(S::VISIT);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("a_strength_constant_takes_its_op_from_the_code", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn visit<W: EraWord, S: Strength>(record: &W) {\n    record.fetch_add(1, S::VISIT);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "rmw")]),
    ("a_strength_constant_takes_its_op_from_the_code", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn visit<W: EraWord, S: Strength>(record: &W) {\n    record.fetch_and(1, S::VISIT);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "rmw")]),
    ("a_strength_constant_takes_its_op_from_the_code", CREDIT, "impl Strength for Sequential {\n    const RELOAD: Ordering = Ordering::SeqCst;\n}\nfn visit<W: EraWord, S: Strength>(record: &W) {\n    record.store(0, S::RELOAD);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "store")]),
    ("a_strength_constant_passed_to_two_ops_is_unread", CREDIT, "impl Strength for Sequential {\n    const RELOAD: Ordering = Ordering::SeqCst;\n}\nfn visit<W: EraWord, S: Strength>(record: &W) {\n    record.store(0, S::RELOAD);\n    record.load(S::RELOAD);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a_strength_constant_passed_to_two_ops_is_unread", CREDIT, "impl Strength for Sequential {\n    const RELOAD: Ordering = Ordering::SeqCst;\n}\nfn visit<W: EraWord, S: Strength>(record: &W) {\n    record.store(0, S::RELOAD);\n    apply(S::RELOAD);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a constant's `S::NAME`: an accepted mention inside a candidate rejected at its start", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn visit<W: EraWord, S: Strength>(record: &W) {\n    record.load(XS::S::VISIT);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("a constant's `S::NAME`: an accepted mention inside a candidate whose name differs", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn visit<W: EraWord, S: Strength>(record: &W) {\n    record.load(S::S::VISIT);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("a strength constant whose initializer starts on the next line", CREDIT, "impl Strength for Sequential {\n    const RELOAD: Ordering =\n        Ordering::SeqCst;\n}\n", &[(3, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a_hook_with_a_body_is_a_fence_site", GRACE, "trait Strength {\n    fn fence_park() {}\n    fn fence_clear() {}\n    fn fence_retire() {}\n    fn fence_certify() {}\n    fn fence_other() {}\n}\nfn pin<S: Strength>() {\n    S::fence_park();\n    S::fence_clear();\n    S::fence_retire();\n    S::fence_certify();\n    S::fence_other();\n}\n", &[(13, "S::fence_other();", "fence", "fence")]),
    ("sites in the order of their starts", FILL, "fn extra(state: &AtomicU64) {\n    state.load(Ordering::Acquire);\n    std::sync::atomic::fence(Ordering::SeqCst);\n}\n", &[(2, "Ordering::Acquire", "Acquire", "load"), (3, "std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a raw variant: the site spans its whole entry", FILL, "fn peek(s: &AtomicU64) -> u64 { s.load(Ordering::r#Acquire) }\n", &[(1, "Ordering::r#Acquire", "Acquire", "load")]),
    ("a raw method name", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.r#load(Ordering::Acquire)\n}\n", &[(2, "Ordering::Acquire", "Acquire", "load")]),
    ("a raw `Ordering`", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.load(r#Ordering::Acquire)\n}\n", &[(2, "r#Ordering::Acquire", "Acquire", "load")]),
    ("a raw constant mention", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) -> u64 {\n    r.load(S::r#VISIT)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("call_op: an earlier operand that holds `->`", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    s.compare_exchange(a -> b, 1, Ordering::SeqCst, Ordering::Acquire)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread"), (2, "Ordering::Acquire", "Acquire", "unread")]),
    ("call_op: an earlier operand that holds `-`", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    s.compare_exchange(a - b, 1, Ordering::SeqCst, Ordering::Acquire)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "rmw"), (2, "Ordering::Acquire", "Acquire", "load")]),
    ("call_op: an earlier operand that holds `=>`", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    s.compare_exchange(a => b, 1, Ordering::SeqCst, Ordering::Acquire)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread"), (2, "Ordering::Acquire", "Acquire", "unread")]),
    ("call_op: an earlier operand that holds `=`", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    s.compare_exchange(a = b, 1, Ordering::SeqCst, Ordering::Acquire)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "rmw"), (2, "Ordering::Acquire", "Acquire", "load")]),
    ("look-alikes in literals and a comment beside a path written apart", FILL, "fn peek(state: &AtomicU64) -> u64 {\n    let _ = \"Ordering::Acquire\";\n    let _ = r\"Ordering::SeqCst\";\n    /* Ordering::Release */\n    state.load(Ordering/* gap */::\n        Acquire)\n}\n", &[(5, "Ordering/* gap */::\n        Acquire", "Acquire", "load")]),
    ("CONSTANT: a raw `const` is a name", GRACE, "impl Strength for Sequential {\n    r#const VISIT: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) -> u64 {\n    r.load(S::VISIT)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("CONSTANT: the same with `const`", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) -> u64 {\n    r.load(S::VISIT)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("a constant's name outside ASCII beside a mention spelled otherwise", GRACE, "impl Strength for Sequential {\n    const CL\u{c9}: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) {\n    r.load(S::CL\u{c9});\n    r.store(0, S::CLE\u{301});\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a constant's name outside ASCII beside a path of another type", GRACE, "impl Strength for Sequential {\n    const CL\u{c9}: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) {\n    r.load(S::CL\u{c9});\n    r.store(0, T::CLE\u{301});\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("CONSTANT: a metavariable named `const` is a name", GRACE, "impl Strength for Sequential {\n    $const VISIT: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) -> u64 {\n    r.load(S::VISIT)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("CONSTANT: a metavariable named `const` with a space behind its `$`", GRACE, "impl Strength for Sequential {\n    $ const VISIT: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) -> u64 {\n    r.load(S::VISIT)\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("an ASCII constant beside a mention of another name outside ASCII", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) {\n    r.load(S::VISIT);\n    r.store(0, S::r#CAF\u{c9});\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("an ASCII constant beside a mention written with U+212A", GRACE, "impl Strength for Sequential {\n    const KEY: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) {\n    r.load(S::KEY);\n    r.store(0, S::\u{212a}EY);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("an ASCII constant beside a mention of another ASCII name", GRACE, "impl Strength for Sequential {\n    const KEY: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) {\n    r.load(S::KEY);\n    r.store(0, S::XEY);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("a constant written with U+212A beside an ASCII mention of the same name", GRACE, "impl Strength for Sequential {\n    const \u{212a}EY: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) {\n    r.load(S::\u{212a}EY);\n    r.store(0, S::KEY);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a constant written with U+212A beside an ASCII mention of another name", GRACE, "impl Strength for Sequential {\n    const \u{212a}EY: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) {\n    r.load(S::\u{212a}EY);\n    r.store(0, S::XEY);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("a pinned constant beside a mention of another name outside ASCII", CREDIT, "impl Strength for Sequential {\n    const RELOAD: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) {\n    r.store(0, S::CAF\u{c9});\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("a constant's mention behind a dollar sign", GRACE, "const KEY: Ordering = Ordering::SeqCst;\nmacro_rules! read_other { ($S:ident, $a:expr) => { $a.load($S::KEY) }; }\n", &[(1, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a constant's mention behind a dollar sign and a space", GRACE, "const KEY: Ordering = Ordering::SeqCst;\nmacro_rules! read_other { ($S:ident, $a:expr) => { $a.load($ S::KEY) }; }\n", &[(1, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a dollar sign in a bracket group before a mention", GRACE, "const KEY: Ordering = Ordering::SeqCst;\nmacro_rules! read_other { ($a:expr) => { $a.load([$] S::KEY) }; }\n", &[(1, "Ordering::SeqCst", "SeqCst", "load")]),
    ("a constant's mention with no dollar sign", GRACE, "const KEY: Ordering = Ordering::SeqCst;\nmacro_rules! read_other { ($S:ident, $a:expr) => { $a.load(S::KEY) }; }\n", &[(1, "Ordering::SeqCst", "SeqCst", "load")]),
    ("look-alike mentions in a comment and a string beside a live one", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) {\n    r.load(S::VISIT);\n    // r.store(0, S::VISIT);\n    let _ = \"r.store(0, S::VISIT)\";\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "load")]),
    ("look-alike spellings in a string and a comment", FILL, "fn peek(state: &AtomicU64) -> u64 {\n    let _ = \"Ordering as O\";\n    /* use Ordering::*; */\n    state.load(Ordering::Acquire)\n}\n", &[(4, "Ordering::Acquire", "Acquire", "load")]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "fn peek<W>() { <W as Foo<Bar<Baz>>>::acquire_fence(); }\n", &[(1, "<W as Foo<Bar<Baz>>>::acquire_fence();", "fence", "fence")]),
    ("the callee's last character: `:`", FILL, "fn f() {\n    a:fence();\n}\n", &[(2, "fence();", "fence", "fence")]),
    ("a fence method call: U+200E after the dot", FILL, "fn extra(x: &W) {\n    x.\u{200e}fence(Ordering::SeqCst);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a fence method call: nothing after the dot", FILL, "fn extra(x: &W) {\n    x.fence(Ordering::SeqCst);\n}\n", &[(2, "Ordering::SeqCst", "SeqCst", "unread")]),
    ("a fence definition: U+200E after `fn`", GRACE, "fn\u{200e}fence_park() {}\n", &[]),
    ("a fence definition: a space after `fn`", GRACE, "fn fence_park() {}\n", &[]),
    ("a fence path: U+203F inside its first name", FILL, "fn extra() {\n    a\u{203f}b::fence(Ordering::SeqCst);\n}\n", &[(2, "a\u{203f}b::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a fence path: U+00B7 inside its first name", FILL, "fn extra() {\n    a\u{b7}b::fence(Ordering::SeqCst);\n}\n", &[(2, "a\u{b7}b::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a fence path: a letter inside its first name", FILL, "fn extra() {\n    ab::fence(Ordering::SeqCst);\n}\n", &[(2, "ab::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a fence path: U+0338 joins a name and `as`", FILL, "fn extra() {\n    a\u{338}as ::fence(Ordering::SeqCst);\n}\n", &[(2, "a\u{338}as ::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a fence path: a space between a name and `as`", FILL, "fn extra() {\n    a as ::fence(Ordering::SeqCst);\n}\n", &[(2, "::fence(Ordering::SeqCst);", "fence", "fence")]),
    ("a hook body behind a braced type macro", GRACE, "trait Strength {\n    fn fence_pin() -> unit! {} {\n        std::sync::atomic::fence(Ordering::SeqCst);\n    }\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(3, "std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence"), (7, "S::fence_pin();", "fence", "fence")]),
    ("an empty hook body behind a braced const argument", GRACE, "trait Strength {\n    fn fence_pin() -> Marker<{ 1 }> {}\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[]),
    ("a hook declaration before a sibling's empty body", GRACE, "trait Strength {\n    fn fence_pin();\n    fn other() {}\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(6, "S::fence_pin();", "fence", "fence")]),
    ("a hook body that holds an inner doc comment alone", GRACE, "trait Strength {\n    fn fence_pin() {\n        //! note\n    }\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[]),
    ("an empty hook called through another qualifier", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nfn pin<T: Strength>() {\n    T::fence_pin();\n}\n", &[(5, "T::fence_pin();", "fence", "fence")]),
    ("a hook name in a macro's input with no parameter list before an empty group", GRACE, "trait Strength {\n    fn fence_pin();\n}\nfn pin<S: Strength>() {\n    let _ = stringify!(fn fence_pin, {});\n    S::fence_pin();\n}\n", &[(6, "S::fence_pin();", "fence", "fence")]),
    ("a hook definition among a macro invocation's tokens beside a declaration", GRACE, "trait Strength {\n    fn fence_pin();\n}\nfn pin<S: Strength>() {\n    let _ = stringify!(fn fence_pin() {});\n    S::fence_pin();\n}\n", &[(6, "S::fence_pin();", "fence", "fence")]),
    ("a hook definition with two brace groups among a macro invocation's tokens beside a declaration", GRACE, "trait Strength {\n    fn fence_pin();\n}\nmake!(fn fence_pin(), {}, { std::sync::atomic::fence(Ordering::SeqCst); });\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(4, "std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence"), (6, "S::fence_pin();", "fence", "fence")]),
    ("a hook definition whose parameter group is a fragment beside a declaration", GRACE, "trait Strength {\n    fn fence_pin();\n}\nmacro_rules! hook {\n    ($params:tt) => {\n        fn fence_pin $params { std::sync::atomic::fence(Ordering::SeqCst); }\n    };\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(6, "std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence"), (10, "S::fence_pin();", "fence", "fence")]),
    ("a hook definition among a macro invocation's tokens beside an empty default body", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nfn pin<S: Strength>() {\n    let _ = stringify!(fn fence_pin() {});\n    S::fence_pin();\n}\n", &[(6, "S::fence_pin();", "fence", "fence")]),
    ("a hook definition with two brace groups among a macro invocation's tokens beside an empty default body", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nmake!(fn fence_pin(), {}, { std::sync::atomic::fence(Ordering::SeqCst); });\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(4, "std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence"), (6, "S::fence_pin();", "fence", "fence")]),
    ("a hook definition whose parameter group is a fragment beside an empty default body", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nmacro_rules! hook {\n    ($params:tt) => {\n        fn fence_pin $params { std::sync::atomic::fence(Ordering::SeqCst); }\n    };\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(6, "std::sync::atomic::fence(Ordering::SeqCst);", "fence", "fence"), (10, "S::fence_pin();", "fence", "fence")]),
    ("a hook name in a macro's input with no parameter list beside an empty default body", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nfn pin<S: Strength>() {\n    let _ = stringify!(fn fence_pin, {});\n    S::fence_pin();\n}\n", &[(6, "S::fence_pin();", "fence", "fence")]),
    ("a hook definition in a matcher beside a declaration", GRACE, "trait Strength {\n    fn fence_pin();\n}\nmacro_rules! m {\n    (fn fence_pin() {}) => {};\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(8, "S::fence_pin();", "fence", "fence")]),
    ("a hook definition in a repetition of a second arm's matcher beside an empty default body", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nmacro_rules! m {\n    () => {};\n    ($(fn fence_pin() { $($body:tt)* })*) => {};\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(9, "S::fence_pin();", "fence", "fence")]),
    ("an empty hook body in a transcriber", GRACE, "macro_rules! hooks {\n    ($t:ty) => {\n        impl Strength for $t {\n            fn fence_pin() {}\n        }\n    };\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[]),
    ("a hook body that is a fragment before a later item's empty body", GRACE, "macro_rules! make {\n    ($body:tt) => {\n        trait Strength {\n            fn fence_pin() $body fn helper() {}\n        }\n    };\n}\nmake!({ core::hint::black_box(()); });\nimpl Strength for () {}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(11, "S::fence_pin();", "fence", "fence")]),
    ("a hook body that is a fragment", GRACE, "macro_rules! make {\n    ($body:tt) => {\n        trait Strength {\n            fn fence_pin() $body\n        }\n    };\n}\nmake!({ core::hint::black_box(()); });\nimpl Strength for () {}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(11, "S::fence_pin();", "fence", "fence")]),
    ("an empty hook body in a match guard's block", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nfn probe() {\n    match () {\n        _ if { fn fence_pin() {} true } => (),\n        _ => (),\n    }\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[]),
    ("an empty hook body in a repetition of a second arm's matcher beside an empty default body", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nmacro_rules! m {\n    () => {};\n    ($(fn fence_pin() {} $tag:ident;)*) => {};\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(9, "S::fence_pin();", "fence", "fence")]),
    ("a hook definition in the matcher of a macro with a raw name beside a declaration", GRACE, "trait Strength {\n    fn fence_pin();\n}\nmacro_rules! r#m {\n    (fn fence_pin() {}) => {};\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[(8, "S::fence_pin();", "fence", "fence")]),
    ("an empty hook body behind a where clause", GRACE, "trait Strength {\n    fn fence_pin() where Self: Sized {}\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[]),
    ("an empty hook body behind a generic list", GRACE, "trait Strength {\n    fn fence_pin<T>() {}\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &[]),
    ("a `$` fence call in a transcriber with no `fn` before it", FILL, "macro_rules! hooks { ($fence_hook:ident) => { $fence_hook() }; }\n", &[(1, "$fence_hook()", "fence", "fence")]),
];

#[rustfmt::skip]
const DEFECT_ROWS: &[DefectRow] = &[
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "use std::sync::atomic::Ordering::{Acquire};\n", &["crates/kestrike/src/storage/fill.rs:1: Acquire outside an Ordering:: path hides its site from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "use std::sync::atomic::Ordering::*;\n", &["crates/kestrike/src/storage/fill.rs:1: Ordering::* hides the sites it names from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "use std::sync::atomic::Ordering as O;\n", &["crates/kestrike/src/storage/fill.rs:1: Ordering as hides the sites it names from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "type O = Ordering;\nfn peek(s: &AtomicU64) -> u64 { s.load(O::Acquire) }\n", &["crates/kestrike/src/storage/fill.rs:2: Acquire outside an Ordering:: path hides its site from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "type O<'a> = Ordering;\nfn peek(s: &AtomicU64) -> u64 { s.load(O::SeqCst) }\n", &["crates/kestrike/src/storage/fill.rs:2: SeqCst outside an Ordering:: path hides its site from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "fn peek(s: &AtomicU64) -> u64 { s.load(<Ordering>::Acquire) }\n", &["crates/kestrike/src/storage/fill.rs:1: Acquire outside an Ordering:: path hides its site from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "fn peek(s: &AtomicU64) -> u64 { s.load(<std::sync::atomic::Ordering>::Acquire) }\n", &["crates/kestrike/src/storage/fill.rs:1: Acquire outside an Ordering:: path hides its site from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "fn peek(s: &AtomicU64) -> u64 { s.load(Ordering::r#Acquire) }\n", &[]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "macro_rules! o { ($t:ident) => { $t::SeqCst }; }\n", &["crates/kestrike/src/storage/fill.rs:1: SeqCst outside an Ordering:: path hides its site from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "fn peek<W: FillWord>() { let f = W::acquire_fence; f(); }\n", &["crates/kestrike/src/storage/fill.rs:1: a fence path named outside a call hides the sites it names from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "fn peek<W: FillWord>() { (W::acquire_fence)(); }\n", &["crates/kestrike/src/storage/fill.rs:1: a fence path named outside a call hides the sites it names from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "fn peek() { std::convert::identity(std::sync::atomic::fence); }\n", &["crates/kestrike/src/storage/fill.rs:1: a fence path named outside a call hides the sites it names from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "fn peek(order: Ordering) { apply(order, std::sync::atomic::fence); }\n", &["crates/kestrike/src/storage/fill.rs:1: a fence path named outside a call hides the sites it names from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "fn peek(word: &W) { word.acquire_fence(); }\n", &["crates/kestrike/src/storage/fill.rs:1: a fence called as a method hides the sites it names from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "fn peek() { $crate::x::settle_fence(); }\n", &["crates/kestrike/src/storage/fill.rs:1: a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("a_hidden_spelling_of_an_ordering_is_refused", FILL, "fn peek<W>() { <W as Foo<Bar<Baz>>>::acquire_fence(); }\n", &[]),
    ("an_ordering_type_in_a_type_position_is_no_spelling", FILL, "fn pick(_: Option<Ordering>) -> Option<Ordering> {\n    None\n}\n", &[]),
    ("a_forwarder_that_passes_another_fence_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, settle);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! holds a $fence call, and 0 of its 1 production invocations pass std::sync::atomic::fence"]),
    ("a_forwarder_that_passes_another_fence_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nimpl FillWord for std::sync::atomic::AtomicU64 {\n    fn acquire_fence() {}\n}\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! holds a $fence call, and 0 of its 0 production invocations pass std::sync::atomic::fence"]),
    ("a_forwarder_that_passes_another_fence_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, settle);\nstringify!(u8, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: stringify! receives std::sync::atomic::fence and holds no $fence call", "crates/kestrike/src/storage/fill.rs: forward_fill_word! holds a $fence call, and 0 of its 1 production invocations pass std::sync::atomic::fence"]),
    ("a_forwarder_that_passes_another_fence_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\nfn stray() {\n    $fence(Ordering::Acquire);\n}\n", &["crates/kestrike/src/storage/fill.rs: line 13: a $fence call lies in no macro_rules! body"]),
    ("a_forwarder_that_passes_another_fence_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\nforward_fill_word![std::sync::atomic::AtomicU32, settle];\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! holds a $fence call, and 1 of its 2 production invocations pass std::sync::atomic::fence"]),
    ("a_forwarder_that_passes_another_fence_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\nforward_fill_word! {std::sync::atomic::AtomicU32, settle}\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! holds a $fence call, and 1 of its 2 production invocations pass std::sync::atomic::fence"]),
    ("a_forwarder_that_passes_another_fence_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\nforward_fill_word ! (std::sync::atomic::AtomicU32, settle);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! holds a $fence call, and 1 of its 2 production invocations pass std::sync::atomic::fence"]),
    ("a_forwarder_that_passes_another_fence_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nimpl FillWord for std::sync::atomic::AtomicU64 {\n    fn acquire_fence() {}\n}\nmacro_rules! spare {\n    (unused) => {\n        forward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n    };\n    () => {};\n}\nspare!();\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is invoked among another macro's tokens, which the matcher cannot expand", "crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_passes_another_fence_is_refused", FILL, "impl FillWord for std::sync::atomic::AtomicU64 {\n    fn acquire_fence() {}\n}\nmacro_rules! spare {\n    (unused) => {\nmacro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n    };\n    () => {};\n}\nspare!();\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! receives std::sync::atomic::fence and holds no $fence call", "crates/kestrike/src/storage/fill.rs: spare! holds a $fence call, and 0 of its 1 production invocations pass std::sync::atomic::fence", "crates/kestrike/src/storage/fill.rs: spare! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_passes_another_fence_is_refused", FILL, "impl FillWord for std::sync::atomic::AtomicU64 {\n    fn acquire_fence() {}\n}\nmacro_rules! r#spare {\n    (unused) => {\nmacro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n    };\n    () => {};\n}\nspare!();\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! receives std::sync::atomic::fence and holds no $fence call", "crates/kestrike/src/storage/fill.rs: spare! holds a $fence call, and 0 of its 1 production invocations pass std::sync::atomic::fence", "crates/kestrike/src/storage/fill.rs: spare! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($fence:path, $_unused:path) => {\n        impl FillWord for std::sync::atomic::AtomicU64 {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nfn noop<T>(_: T) {}\nforward_fill_word!(noop, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n        }\n    };\n    (unused, $fence:path) => {\n        fn acquire_fence() {\n            $fence(Ordering::Acquire);\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $($rest:tt)*) => {};\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    (std::sync::atomic::AtomicU64, $other:path) => {};\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n    () => {};\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path, $spare:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nmacro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl Spare for $atomic {}\n    };\n}\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nmacro_rules ! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl Spare for $atomic {}\n    };\n}\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nmacro_rules! forward_fill_word (\n    ($atomic:ty, $fence:path) => {\n        impl Spare for $atomic {}\n    };\n);\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nmacro_rules! r#forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl Spare for $atomic {}\n    };\n}\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "forward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n\nmacro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "mod forwarders {\nmacro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforwarders::forward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nconst SPARE: u8 = 0;\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &[]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($word:ty, $fence:path) => {\n        impl FillWord for $word {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &[]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    }\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &[]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    // The arm.\n    (\n        $atomic:ty,\n        $fence:path\n    ) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &[]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n// Another word.\nforward_fill_word!(std::sync::atomic::AtomicUsize, std::sync::atomic::fence);\n", &[]),
    ("a_test_only_element_the_matcher_cuts_is_refused", FILL, "fn extra(n: u8) -> u8 {\n    match n {\n        2 | 3 => 2,\n        #[cfg(test)]\n        0 | 1 => 1,\n        _ => 0,\n    }\n}\n", &["crates/kestrike/src/storage/fill.rs:4: a test-only element whose end the matcher reads more than one way; parenthesize its `<`, `>` or `|`, or move it into a test-only block or module"]),
    ("a_test_only_element_the_matcher_cuts_is_refused", GRACE, "pub(crate) fn unpin<W: EraWord>(record: &W) {\n    #[cfg(test)]\n    pick::<u8, u8>({ record.store(INACTIVE, Ordering::Release); 1 });\n    record.store(INACTIVE, Ordering::Relaxed);\n}\n", &["crates/kestrike/src/storage/grace.rs:2: a test-only element whose end the matcher reads more than one way; parenthesize its `<`, `>` or `|`, or move it into a test-only block or module"]),
    ("a_test_only_element_the_matcher_cuts_is_refused", GRACE, "pub(crate) fn unpin<W: EraWord>(record: &W) {\n    #[cfg(test)]\n    hook = |a, b| { record.store(INACTIVE, Ordering::Release); };\n    record.store(INACTIVE, Ordering::Relaxed);\n}\n", &["crates/kestrike/src/storage/grace.rs:2: a test-only element whose end the matcher reads more than one way; parenthesize its `<`, `>` or `|`, or move it into a test-only block or module"]),
    ("a_test_only_element_the_matcher_cuts_is_refused", GRACE, "pub(crate) fn unpin<W: EraWord>(record: &W) {\n    struct _S(#[cfg(test)] fn() -> W<u8, { record.store(INACTIVE, Ordering::Release); 1 }>, u8);\n    record.store(INACTIVE, Ordering::Relaxed);\n}\n", &["crates/kestrike/src/storage/grace.rs:2: a test-only element whose end the matcher reads more than one way; parenthesize its `<`, `>` or `|`, or move it into a test-only block or module"]),
    ("a_test_only_element_the_matcher_cuts_is_refused", FILL, "pub(crate) fn observe<W: FillWord>(state: &W, next_serial: u64) -> Result<Record, Malformed> {\n    match next_serial {\n        #[cfg(test)]\n        0 => pick::<u8, u8>(decode(state.load(Ordering::Acquire), next_serial)),\n        _ => decode(state.load(Ordering::Relaxed), next_serial),\n    }\n}\n", &["crates/kestrike/src/storage/fill.rs:3: a test-only element whose end the matcher reads more than one way; parenthesize its `<`, `>` or `|`, or move it into a test-only block or module"]),
    ("a_test_only_element_the_matcher_cuts_is_refused", FILL, "with_probe!(; #[cfg(test)] B> fn extra(state: &AtomicU64) { state.load(Ordering::Relaxed); });\n", &["crates/kestrike/src/storage/fill.rs:1: a test-only element whose end the matcher reads more than one way; parenthesize its `<`, `>` or `|`, or move it into a test-only block or module"]),
    ("a_test_only_element_the_matcher_cuts_is_refused", FILL, "fn extra<A, #[cfg(test)] B>(a: A) -> A {\n    a\n}\n", &["crates/kestrike/src/storage/fill.rs:1: a test-only element whose end the matcher reads more than one way; parenthesize its `<`, `>` or `|`, or move it into a test-only block or module"]),
    ("a_test_only_element_the_matcher_cuts_is_refused", FILL, "fn extra() {\n    #[cfg(test)]\n    let sum = |a, b| a + b;\n}\n", &["crates/kestrike/src/storage/fill.rs:2: a test-only element whose end the matcher reads more than one way; parenthesize its `<`, `>` or `|`, or move it into a test-only block or module"]),
    ("a_test_only_element_the_matcher_cuts_is_refused", GRACE, "pub(crate) fn unpin<W: EraWord>(record: &W) {\n    let _ = (a | b, #[cfg(test)] if pick::<u8, u8>() { record.store(INACTIVE, Ordering::Release); 1 } else { 2 });\n    record.store(INACTIVE, Ordering::Relaxed);\n}\n", &["crates/kestrike/src/storage/grace.rs:2: a test-only element whose end the matcher reads more than one way; parenthesize its `<`, `>` or `|`, or move it into a test-only block or module"]),
    ("a_test_only_element_the_matcher_cuts_is_refused", FILL, "fn extra(n: u8) -> u8 {\n    match n {\n        #[cfg(test)]\n        0 | 1 => 1,\n        _ => 0,\n    }\n}\n", &[]),
    ("a_test_only_element_the_matcher_cuts_is_refused", FILL, "#[cfg(test)]\nmod probes {\n    #[cfg(all(test, loom))]\n    const ROOM: usize = 1 << 12;\n}\n", &[]),
    ("a_test_only_element_the_matcher_cuts_is_refused", FILL, "#[cfg(test)]\nextern \"C\" fn probe<A, B>() {}\n", &[]),
    ("a_test_only_element_the_matcher_cuts_is_refused", FILL, "#[cfg(test)]\nextern fn probe<A, B>() {}\n", &[]),
    ("SPELLING: a mark outside ASCII after `as`", FILL, "use std::sync::atomic::Ordering as\u{301} O;\n", &[]),
    ("VARIANT: a mark outside ASCII after it", FILL, "fn peek() { Acquire\u{301} }\n", &[]),
    ("a macro_rules! definition: a mark outside ASCII after a word before it", FILL, "x\u{301}macro_rules!forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: line 5: a $fence call lies in no macro_rules! body", "crates/kestrike/src/storage/fill.rs: forward_fill_word! receives std::sync::atomic::fence and holds no $fence call"]),
    ("MACRO: a mark outside ASCII before the bang", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\nspare\u{301}!(forward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence););\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is invoked among another macro's tokens, which the matcher cannot expand", "crates/kestrike/src/storage/fill.rs: forward_fill_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("SPELLING: a comment with a character outside ASCII inside the match", FILL, "use std::sync::atomic::Ordering/*\u{e9}*/::*;\n", &["crates/kestrike/src/storage/fill.rs:1: Ordering     ::* hides the sites it names from the matcher"]),
    ("the callee's last character: `:`", FILL, "fn f() {\n    a:fence();\n}\n", &[]),
    ("a forwarder invocation without its `;`", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence)\n", &["crates/kestrike/src/storage/fill.rs:11: a fence path named outside a call hides the sites it names from the matcher", "crates/kestrike/src/storage/fill.rs: forward_fill_word! holds a $fence call, and 0 of its 1 production invocations pass std::sync::atomic::fence"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", SEQUENCE, "macro_rules! forward_seq_word {\n    () => {};\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_seq_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/index/sequence.rs: forward_seq_word! is not one arm ($name:ty, $fence:path) => {..} that its production invocations directly follow"]),
    ("a word directly before `$fence`", FILL, "macro_rules! fwd {\n    ($s:ty, $fence:path) => {\n        return$fence(Ordering::SeqCst)\n    };\n}\n", &["crates/kestrike/src/storage/fill.rs: fwd! holds a $fence call, and 0 of its 0 production invocations pass std::sync::atomic::fence"]),
    ("a word and a space before `$fence`", FILL, "macro_rules! fwd {\n    ($s:ty, $fence:path) => {\n        return $fence(Ordering::SeqCst)\n    };\n}\n", &["crates/kestrike/src/storage/fill.rs: fwd! holds a $fence call, and 0 of its 0 production invocations pass std::sync::atomic::fence"]),
    ("a raw final segment of a fence path", FILL, "fn extra() {\n    std::sync::atomic::r#fence(Ordering::SeqCst);\n}\n", &[]),
    ("a raw intermediate segment of a fence path", FILL, "fn extra() {\n    std::r#sync::atomic::fence(Ordering::SeqCst);\n}\n", &[]),
    ("a raw fence definition", FILL, "fn r#fence() {}\n", &[]),
    ("a raw fence method call", FILL, "fn extra(x: &W) {\n    x.r#fence();\n}\n", &["crates/kestrike/src/storage/fill.rs:2: a fence called as a method hides the sites it names from the matcher"]),
    ("a `$fence` call behind a path segment", FILL, "macro_rules! fwd {\n    ($s:ty, $fence:path) => {\n        x::$fence(Ordering::SeqCst)\n    };\n}\nfwd!(u8, settle);\n", &[]),
    ("a bare `$fence` call", FILL, "macro_rules! fwd {\n    ($s:ty, $fence:path) => {\n        $fence(Ordering::SeqCst)\n    };\n}\nfwd!(u8, settle);\n", &["crates/kestrike/src/storage/fill.rs: fwd! holds a $fence call, and 0 of its 1 production invocations pass std::sync::atomic::fence"]),
    ("a word and a space before a rooted fence path", FILL, "fn extra() -> u8 {\n    return ::std::sync::atomic::fence(Ordering::SeqCst);\n}\n", &[]),
    ("a fence path at the window's edge: the path's first character 200 code points back", FILL, "fn extra() {\n    std::sync::atomic::                                                                                                                                                                                     fence(Ordering::SeqCst);\n}\n", &[]),
    ("a fence path at the window's edge: the path's first character 201 code points back", FILL, "fn extra() {\n    std::sync::atomic::                                                                                                                                                                                      fence(Ordering::SeqCst);\n}\n", &[]),
    ("a test-only item among a macro's tokens", FILL, "m!(#[cfg(test)] fn probe(state: &AtomicU64) -> u64 { state.load(Ordering::Acquire) });\n", &[]),
    ("defects in the order of their kinds", FILL, "fn a(w: &W) { w.acquire_fence(); }\nfn extra<A, #[cfg(test)] B>(a: A) -> A { a }\nfn peek() { Acquire }\nuse std::sync::atomic::Ordering::*;\n", &["crates/kestrike/src/storage/fill.rs:4: Ordering::* hides the sites it names from the matcher", "crates/kestrike/src/storage/fill.rs:3: Acquire outside an Ordering:: path hides its site from the matcher", "crates/kestrike/src/storage/fill.rs:2: a test-only element whose end the matcher reads more than one way; parenthesize its `<`, `>` or `|`, or move it into a test-only block or module", "crates/kestrike/src/storage/fill.rs:1: a fence called as a method hides the sites it names from the matcher"]),
    ("the callee's last character: a qualified path at column 0 after a line that ends in a word character", FILL, "fn extra<W: FillWord>() {\n    x\n<W>::acquire_fence();\n}\n", &[]),
    ("a_forwarder_that_passes_another_fence_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::compiler_fence);\n", &["crates/kestrike/src/storage/fill.rs:11: a fence path named outside a call hides the sites it names from the matcher", "crates/kestrike/src/storage/fill.rs: forward_fill_word! holds a $fence call, and 0 of its 1 production invocations pass std::sync::atomic::fence"]),
    ("a fence name without `$` before `:`", FILL, "struct S {\n    acquire_fence: u8,\n}\n", &["crates/kestrike/src/storage/fill.rs:2: a fence path named outside a call hides the sites it names from the matcher"]),
    ("a_forwarder_that_is_not_one_arm_its_invocations_directly_follow_is_refused", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n#[cfg(all(test, loom))]\nforward_fill_word!(loom::sync::atomic::AtomicU64, loom::sync::atomic::fence);\n", &[]),
    ("SPELLING: U+200E before `as`", FILL, "use std::sync::atomic::Ordering\u{200e} as O;\n", &["crates/kestrike/src/storage/fill.rs:1: Ordering\u{200e} as hides the sites it names from the matcher"]),
    ("SPELLING: U+200F before `*`", FILL, "use std::sync::atomic::Ordering::\u{200f}*;\n", &["crates/kestrike/src/storage/fill.rs:1: Ordering::\u{200f}* hides the sites it names from the matcher"]),
    ("SPELLING: a raw `as` is a name", FILL, "m!(Ordering r#as O);\n", &[]),
    ("SPELLING: `as` among a macro's tokens", FILL, "m!(Ordering as O);\n", &["crates/kestrike/src/storage/fill.rs:1: Ordering as hides the sites it names from the matcher"]),
    ("look-alikes in literals and a comment beside a path written apart", FILL, "fn peek(state: &AtomicU64) -> u64 {\n    let _ = \"Ordering::Acquire\";\n    let _ = r\"Ordering::SeqCst\";\n    /* Ordering::Release */\n    state.load(Ordering/* gap */::\n        Acquire)\n}\n", &[]),
    ("FENCE_PATH: a path that ends in a word and a newline", FILL, "fn extra() {\n    <W>::x\nfence(Ordering::SeqCst);\n}\n", &["crates/kestrike/src/storage/fill.rs:3: a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("a hook's definition: a character other than white space after `fn`", GRACE, "trait Strength {\n    fn\u{301} fence_pin() {}\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", &["crates/kestrike/src/storage/grace.rs:2: a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("a fence method call: U+200E after the dot", FILL, "fn extra(x: &W) {\n    x.\u{200e}fence(Ordering::SeqCst);\n}\n", &["crates/kestrike/src/storage/fill.rs:2: a fence called as a method hides the sites it names from the matcher"]),
    ("a fence method call: nothing after the dot", FILL, "fn extra(x: &W) {\n    x.fence(Ordering::SeqCst);\n}\n", &["crates/kestrike/src/storage/fill.rs:2: a fence called as a method hides the sites it names from the matcher"]),
    ("a label whose name holds fence", FILL, "fn extra() {\n    'fence_loop: loop {}\n}\n", &[]),
    ("a lifetime whose name holds fence", FILL, "fn f<'fence>(x: &'fence u8) {}\n", &[]),
    ("a fence definition named by a metavariable", FILL, "macro_rules! hooks { ($fence_hook:ident) => { fn $fence_hook() {} }; }\n", &[]),
    ("an empty hook behind `$S::`", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nmacro_rules! m { ($S:ident) => { $S::fence_pin(); }; }\n", &["crates/kestrike/src/storage/grace.rs:4: a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("an empty hook behind `S::` in a transcriber", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nmacro_rules! m { ($S:ident) => { S::fence_pin(); }; }\n", &[]),
    ("an empty hook behind `$m::S::`", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nmacro_rules! m { ($m:ident) => { $m::S::fence_pin(); }; }\n", &["crates/kestrike/src/storage/grace.rs:4: a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("an empty hook behind `$crate::S::`", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nmacro_rules! m { () => { $crate::S::fence_pin(); }; }\n", &["crates/kestrike/src/storage/grace.rs:4: a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("an empty hook behind `S::` beside a `$` of another statement", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nmacro_rules! m { ($x:expr) => { $x; S::fence_pin(); }; }\n", &[]),
    ("a forwarder inside `return !(..)`", FILL, "fn f() {\n    return !({\nmacro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n    });\n}\n", &[]),
    ("a forwarder inside a macro's group", FILL, "fn f() {\n    spare!({\nmacro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n    });\n}\n", &["crates/kestrike/src/storage/fill.rs: forward_fill_word! is invoked among another macro's tokens, which the matcher cannot expand"]),
    ("a forwarder invoked by its name in another composition", FILL, "macro_rules! fill_caf\u{e9} {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\nfill_cafe\u{301}!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: fill_caf\u{e9}! and fill_cafe\u{301}! are names outside ASCII that the matcher cannot tell apart or join"]),
    ("a forwarder invoked by its name in one composition", FILL, "macro_rules! fill_caf\u{e9} {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\nfill_caf\u{e9}!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &[]),
    ("a second invocation in another composition that passes another path", FILL, "macro_rules! fill_caf\u{e9} {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\nfill_caf\u{e9}!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\nfill_cafe\u{301}!(std::sync::atomic::AtomicU32, settle);\n", &["crates/kestrike/src/storage/fill.rs: fill_caf\u{e9}! and fill_cafe\u{301}! are names outside ASCII that the matcher cannot tell apart or join"]),
    ("another macro outside ASCII that receives the fence behind a forwarder", FILL, "macro_rules! fill_caf\u{e9} {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\nfill_caf\u{e9}!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\nna\u{ef}ve!(std::sync::atomic::AtomicU32, std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs: fill_caf\u{e9}! and na\u{ef}ve! are names outside ASCII that the matcher cannot tell apart or join"]),
    ("two macros outside ASCII, neither a forwarder", FILL, "fn f() {\n    caf\u{e9}!();\n    na\u{ef}ve!();\n}\n", &[]),
    ("a forwarder invocation in square brackets", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\nforward_fill_word![std::sync::atomic::AtomicU32, std::sync::atomic::fence];\n", &["crates/kestrike/src/storage/fill.rs:11: a fence path named outside a call hides the sites it names from the matcher", "crates/kestrike/src/storage/fill.rs: forward_fill_word! holds a $fence call, and 1 of its 2 production invocations pass std::sync::atomic::fence"]),
    ("a forwarder invocation whose type holds another token", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\nforward_fill_word!([u8; 4], std::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs:10: a fence path named outside a call hides the sites it names from the matcher", "crates/kestrike/src/storage/fill.rs: forward_fill_word! holds a $fence call, and 0 of its 1 production invocations pass std::sync::atomic::fence"]),
    ("a forwarder invocation whose type holds white space", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\nforward_fill_word!(std :: sync::atomic::AtomicU64, std::sync::atomic::fence);\n", &[]),
    ("a forwarder invocation that passes another crate's fence", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\nforward_fill_word!(std::sync::atomic::AtomicU64, loom::sync::atomic::fence);\n", &["crates/kestrike/src/storage/fill.rs:10: a fence path named outside a call hides the sites it names from the matcher", "crates/kestrike/src/storage/fill.rs: forward_fill_word! holds a $fence call, and 0 of its 1 production invocations pass std::sync::atomic::fence"]),
];

#[rustfmt::skip]
const REFUSED_ROWS: &[RefusedRow] = &[
    ("ORDERING: a word character outside ASCII before it", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.load(\u{b2}Ordering::Acquire)\n}\n", 2),
    ("ORDERING: a word character outside ASCII after it", FILL, "pub(crate) fn peek(state: &AtomicU64) -> u64 {\n    state.load(Ordering::Acquire\u{b2})\n}\n", 2),
    ("FENCE: a mark outside ASCII before the name", FILL, "fn extra() {\n    std::sync::atomic::\u{301}fence(Ordering::SeqCst);\n}\n", 2),
    ("a definition's `fn`: a mark outside ASCII before the name", FILL, "fn \u{301}fence() {}\nfn extra() {\n    fence();\n}\n", 1),
    ("a definition's `fn`: a character other than white space after it", FILL, "fn\u{b2} fence() {}\n", 1),
    ("a hook's `S::`: a mark outside ASCII before it", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nfn pin<S: Strength>() {\n    \u{301}S::fence_pin();\n}\n", 5),
    ("a hook's `S::`: a word character outside ASCII before it", GRACE, "trait Strength {\n    fn fence_pin() {}\n}\nfn pin<S: Strength>() {\n    \u{b2}S::fence_pin();\n}\n", 5),
    ("a hook's definition: a word character outside ASCII after the name", GRACE, "trait Strength {\n    fn fence_pin\u{b2}() {}\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", 2),
    ("CONSTANT: a word character outside ASCII before it", GRACE, "impl Strength for Sequential {\n    \u{b2}const VISIT: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) -> u64 {\n    r.load(S::VISIT)\n}\n", 2),
    ("CONSTANT: a mark outside ASCII before it", GRACE, "impl Strength for Sequential {\n    \u{301}const VISIT: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) -> u64 {\n    r.load(S::VISIT)\n}\n", 2),
    ("a constant's `S::NAME`: a word character outside ASCII before it", GRACE, "impl Strength for Sequential {\n    const VISIT: Ordering = Ordering::SeqCst;\n}\nfn v<S: Strength>(r: &W) -> u64 {\n    r.load(\u{b2}S::VISIT)\n}\n", 5),
    ("a definition's `fn`: a word character outside ASCII before it", FILL, "\u{b2}fn fence() {}\n", 1),
    ("a hook's definition: a word character outside ASCII before `fn`", GRACE, "trait Strength {\n    \u{b2}fn fence_pin() {}\n}\nfn pin<S: Strength>() {\n    S::fence_pin();\n}\n", 2),
    ("SPELLING: a word character outside ASCII before it", FILL, "use std::sync::atomic::\u{b2}Ordering::*;\n", 1),
    ("SPELLING: a word character outside ASCII after `as`", FILL, "use std::sync::atomic::Ordering as\u{b2} O;\n", 1),
    ("VARIANT: a word character outside ASCII before it", FILL, "fn peek() { \u{b2}Acquire }\n", 1),
    ("FORWARDER and an invocation: a mark outside ASCII before the name", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\n\u{301}forward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", 11),
    ("FORWARDER and an invocation: a word character outside ASCII before the name", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\n\u{b2}forward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", 11),
    ("a macro_rules! definition: a word character outside ASCII before it", FILL, "\u{b2}macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", 1),
    ("a macro_rules! definition: a mark outside ASCII before it", FILL, "\u{301}macro_rules!forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n", 1),
    ("MACRO: a word character outside ASCII before the bang", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\nspare\u{b2}!(forward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence););\n", 12),
    ("MACRO: a word character outside ASCII before `macro_rules`", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n\u{b2}macro_rules! spare { forward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence); }\n", 12),
    ("MACRO: a mark outside ASCII before `macro_rules`", FILL, "macro_rules! forward_fill_word {\n    ($atomic:ty, $fence:path) => {\n        impl FillWord for $atomic {\n            fn acquire_fence() {\n                $fence(Ordering::Acquire);\n            }\n        }\n    };\n}\n\nforward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence);\n\u{301}macro_rules! spare { forward_fill_word!(std::sync::atomic::AtomicU64, std::sync::atomic::fence); }\n", 12),
    ("SPELLING: U+00A0 before `as`", FILL, "use std::sync::atomic::Ordering\u{a0} as O;\n", 1),
    ("SPELLING: U+00A0 before `*`", FILL, "use std::sync::atomic::Ordering::\u{a0}*;\n", 1),
    ("U+00A0 inside a test-only item", FILL, "#[cfg(test)]\nfn probe() {\u{a0}}\nfn live() {}\n", 2),
];

#[rustfmt::skip]
const ANGLE_ROWS: &[AngleRow] = &[
    ("x.store::<$($t)*>(v, Ordering::Release);", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.store::<u64>(v, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.compare_exchange::<$($t)*>($set, Ordering::Acquire, Some);", &[(2, "Ordering::Acquire", "unread")], &[]),
    ("x.store::<$($t)*>>(v, Ordering::Release);", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.store $($f)* (v, Ordering::Release);", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.store::<u8> $($f)* (v, Ordering::Release);", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.fetch_update::<$($p) < * _>(Ordering::AcqRel, Ordering::Acquire, |_| None);", &[(2, "Ordering::AcqRel", "unread"), (2, "Ordering::Acquire", "unread")], &[]),
    ("x.fetch_update::<$($p) ; * _>(Ordering::AcqRel, Ordering::Acquire, |_| None);", &[(2, "Ordering::AcqRel", "unread"), (2, "Ordering::Acquire", "unread")], &[]),
    ("x.fetch_update::<fn(u64) -> Option $($tail)* >, >(Ordering::AcqRel, Ordering::Acquire, |v| Some(v));", &[(2, "Ordering::AcqRel", "unread"), (2, "Ordering::Acquire", "unread")], &[]),
    ("x.fetch_update::<fn(u64) -> Option<u64>, >(Ordering::AcqRel, Ordering::Acquire, |v| Some(v));", &[(2, "Ordering::AcqRel", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.$method(Ordering::SeqCst as $ty, Ordering::Relaxed);", &[(2, "Ordering::SeqCst", "unread")], &[]),
    ("f::<$t>(Ordering::Release);", &[(2, "Ordering::Release", "unread")], &[]),
    ("$x.store(v, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("let _ = 0 < $n && true > (Ordering::Release == Ordering::Relaxed);", &[(2, "Ordering::Release", "unread")], &[]),
    ("let _ = 0 < n && true > (Ordering::Release == Ordering::Relaxed);", &[(2, "Ordering::Release", "unread")], &[]),
    ("fn g() -> bool { 0_u8 < $bound && 1_u8 > (Ordering::Acquire as u8) }", &[(2, "Ordering::Acquire", "unread")], &[]),
    ("x.store(v $(, Ordering::Release)*);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v $(, $(Ordering::Release)*)*);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("f(v $(, Ordering::Release)*);", &[(2, "Ordering::Release", "unread")], &[]),
    ("$x.store(0, Ordering::Relaxed $($junk const N: Ordering = Ordering::Release;)*); x.store(0, S::N);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("$x.store(0, Ordering::Relaxed $($junk const N: Ordering = Ordering::Release;)*);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("const N: Ordering = Ordering::Release; let _ = $v; x.store(0, S::N);", &[(2, "Ordering::Release", "store")], &[]),
    ("{ $(const N: Ordering = Ordering::Release; $v)* } x.store(0, S::N);", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.store(0, S::N); x.store($v, Ordering::Relaxed const N: Ordering = Ordering::Release;);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("m!(const N: Ordering = Ordering::Release;); x.store(0, S::N);", &[(2, "Ordering::Release", "unread")], &[]),
    ("m! { const N: Ordering = Ordering::Release; } x.store(0, S::N);", &[(2, "Ordering::Release", "store")], &[]),
    ("$(impl $ty { const KEY: Ordering = Ordering::SeqCst; })+ x.store(1, S::KEY); x.load(T::KEY);", &[(2, "Ordering::SeqCst", "unread")], &[]),
    ("impl T { const KEY: Ordering = Ordering::SeqCst; } x.store(1, S::KEY); x.load(T::KEY);", &[(2, "Ordering::SeqCst", "store")], &[]),
    ("x.store($ 1, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store($crate::N, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store($r#x, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store($fn, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store($self, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store($in, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store($_, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store($ x, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(${count($v)}, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store::<Vec<u8>>(v, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(n as usize + width::<Result<u8, u16>, ()>() == m, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, (Ordering::Release as $t));", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.compare_exchange(#[$m] spare, a, b, Ordering::AcqRel, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher"]),
    ("x.compare_exchange(#[cfg(any())] spare, a, b, Ordering::AcqRel, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher"]),
    ("x.compare_exchange(a, b, Ordering::AcqRel, Ordering::Acquire);", &[(2, "Ordering::AcqRel", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.store(v,\n        #[allow(unused)]\n        Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot count beside the attribute on line 3 hides its site from the matcher"]),
    ("f(#[cfg(any())] spare, Ordering::Release);", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.store((#[cfg(any())] 1, v).1, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store::<Vec<$t>>(v, Ordering::Release);", &[(2, "Ordering::Release", "unread")], &[]),
    ("'l: loop { x.store(Ordering::Release == o && continue 'l < (return) && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed }); }", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("'l: loop { x.store(Ordering::Release == o && break 'l < (return) && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed }); }", &[(2, "Ordering::Release", "store")], &[]),
    ("'l: loop { x.store(Ordering::Release == o && break 'l <u8>::MIN < 1, n); }", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store::<$crate::T>(v, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("relay!(s.fetch_or(Ordering::AcqRel as u64::<, if n > 0 { Ordering::Relaxed } else { f }));", &[], &["Ordering::AcqRel before the last argument of fetch_or hides its site from the matcher"]),
    ("relay!(s.fetch_or(Ordering::AcqRel as u64::<, Ordering::Relaxed));", &[], &["Ordering::AcqRel before the last argument of fetch_or hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release | Word<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("relay!(s.fetch_or(Ordering::AcqRel as u64 + < a < b => c, last >> ::tag));", &[], &["Ordering::AcqRel before the last argument of fetch_or hides its site from the matcher"]),
    ("relay!(s.fetch_or(Ordering::AcqRel as u64 + < a < b > c, last >> ::tag));", &[], &["Ordering::AcqRel before the last argument of fetch_or hides its site from the matcher"]),
    ("stringify!(s.fetch_or(Ordering::AcqRel as u64::< =>, Ordering::Relaxed >));", &[], &["Ordering::AcqRel before the last argument of fetch_or hides its site from the matcher"]),
    ("stringify!(s.fetch_or(Ordering::AcqRel as u64::< >, Ordering::Relaxed >));", &[], &["Ordering::AcqRel before the last argument of fetch_or hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && Tag::<0> < bound && p < q, if n >> ::core::primitive::u8::MIN != 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && 'a' < limit && p < q, if n >> ::core::primitive::u8::MIN != 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && 1. < limit && n < m, if n >> ::core::primitive::u8::MIN != 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && 1.0 < limit && n < m, if n >> ::core::primitive::u8::MIN != 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(0, if Ordering::Release == o && bits<<<T as Trait<u8, u16>>::SHIFT == 0 { o } else { Ordering::Relaxed });", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(0, if Ordering::Release == o && bits << <T as Trait<u8, u16>>::SHIFT == 0 { o } else { Ordering::Relaxed });", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(Ordering::Release == o && < a, v > ::e);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, if Ordering::Release == <Result<u8, u16> as Pick>::ORDER { a } else { b });", &[(2, "Ordering::Release", "store")], &[]),
    ("stringify!(x.store(Ordering::Release == o && << a, v >> ::e));", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("stringify!(x.store(Ordering::Release == o && < limit, v > ::e));", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release.keep::<u8 ==> 0, u16>());", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release.keep::<u8 == > 0, u16>());", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release.keep::<u8 --> 0, u16>());", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release.keep::<u8 - - > 0, u16>());", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release.keep::<fn(u8) -> u8, u16>());", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release.keep::<fn(u8) > u8, u16>());", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release.keep:: <u8, u16>());", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release.keep <u8, u16>());", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release.keep(g::<u8));", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release.keep::<u8);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && v as u8 <= n, if m > 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && v as u8 < n, if m > 0 { o } else { Ordering::Relaxed });", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(Ordering::Release == o && a << n < m, v >> ::e::K);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && a < < n < m, v >> ::e::K);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.fetch_or(Ordering::AcqRel as u64 + 1 << n < m, v >> ::e);", &[], &["Ordering::AcqRel before the last argument of fetch_or hides its site from the matcher"]),
    ("x.store(v, Ordering::Release.keep::<for<'a, 'b> fn(&'a u8, &'b u8)>());", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release.keep::<for<'a> fn(&'a u8)>());", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as ::w::Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release | ::w::Word<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as p::Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release | p::Word<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as *const Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as &'a mut dyn Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as $crate::Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as <T as Tr>::Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(Ordering::Release as u64 * k < m, v > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release as u64 & k < m, v > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.load::<u8>(Ordering::Acquire);", &[(2, "Ordering::Acquire", "load")], &[]),
    ("x.load::<Vec<u8>>(Ordering::Acquire);", &[(2, "Ordering::Acquire", "load")], &[]),
    ("x.fetch_update::<fn(u64) -> Option<u64>>(Ordering::SeqCst, Ordering::Acquire, f);", &[(2, "Ordering::SeqCst", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.load<u8>(Ordering::Acquire);", &[(2, "Ordering::Acquire", "unread")], &[]),
    ("relay!(x.load::<u8 => u16>(Ordering::Acquire));", &[(2, "Ordering::Acquire", "unread")], &[]),
    ("x.store(g::<u8, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as Word<u8);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release.keep::<u8 <-> 0, u16>());", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release.keep::<u8 <- > 0, u16>());", &[(2, "Ordering::Release", "store")], &[]),
    ("relay!(x.store(v, Ordering::Release.keep::<u8;, u16>()));", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release == <T<u8, u16>>::V);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release == <T<u8, u16>> V);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release == match <T<u8, u16>>::V { _ => o });", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release == r#match <T<u8, u16>>::V { _ => o });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release == true <T<u8, u16>>::V { _ => o });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release == false <T<u8, u16>>::V { _ => o });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as for<'a, 'b> fn(&'a u8, &'b u8));", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as for<'a> fn(&'a u8));", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as <T => U>::Word<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as <T as U>::Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as <a <= b>::Word<c, d>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as <a < = b>::Word<c, d>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as <T as Tr<u8, u16>>::Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("relay!(x.load::<T <= U>(Ordering::Acquire));", &[(2, "Ordering::Acquire", "load")], &[]),
    ("relay!(x.load::<= U>(Ordering::Acquire));", &[(2, "Ordering::Acquire", "unread")], &[]),
    ("stringify!(x.load:<u8>(Ordering::Acquire));", &[(2, "Ordering::Acquire", "unread")], &[]),
    ("x.store(Ordering::Release == o && v as u8 <<= n, if m > 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release.keep::<u8 <<= 0, u16>());", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release.keep::<u8 << 0, u16>());", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release.keep::<u8 <= 0, u16>());", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release.keep::<u8 < = 0, u16>());", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == p as *const _ < q, v > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == p as *const T < q, v > 0);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.fetch_or(Ordering::AcqRel as $t < $n, $v >> ::e);", &[], &["Ordering::AcqRel in a fetch_or call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_or(Ordering::AcqRel as $crate::t < $n, $v >> ::e);", &[], &["Ordering::AcqRel in a fetch_or call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(if let | A = Ordering::Release { a } else { b }, v | w);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(if let A = Ordering::Release { a } else { b }, v | w);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("s.compare_exchange(a? | b, c | d, Ordering::SeqCst, Ordering::Acquire);", &[(2, "Ordering::SeqCst", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("s.compare_exchange(a | b, c | d, Ordering::SeqCst, Ordering::Acquire);", &[(2, "Ordering::SeqCst", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.store(v, Ordering::Release r#as Word<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as a::B<u8>::C<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as fn(u8) -> Result<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as &dyn for<'a> Tr<'a, u8>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as &'a <T as Tr>::Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as ::$m::Word<u8, u16>);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as $root::Word<u8, u16>);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.load(Ordering::Acquire as a::B<u8, u16>::C<u8, u16>);", &[(2, "Ordering::Acquire", "load")], &[]),
    ("x.store(v, Ordering::Release as a::B::<u8>::C<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as <T as Tr>::B<u8>::C<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(Ordering::Release as u8 < n, m > 0);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(Ordering::Release == o && p as a::B<u8> < n, m > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release as a::B<u8>::C < n, m);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release as a::B<u8>::C <= n, m > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release as a::B<u8>::C <<= n, m > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as a::B <= c>::D<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as a::B<u8>::C<u8);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.fetch_or(1, Ordering::AcqRel as unsafe extern \"C\" fn(u8) -> Result<u8, u16>);", &[(2, "Ordering::AcqRel", "rmw")], &[]),
    ("x.store(v, Ordering::Release as &dyn Fn(u8) -> Result<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as for<'a> fn(&'a u8) -> Result<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as fn(u8) -> fn(u8) -> Result<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(Ordering::Release == o && f as fn(u8) -> u8 < n, if m > 0 { o } else { Ordering::Relaxed });", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(Ordering::Release == o && f as fn(u8) -> u8 < n, m);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as fn(u8) -> u8 < n);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && f as fn(u8) -> u8 <= n, m > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && f as fn(u8) -> u8 <<= n, m > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && f as fn(u8) < n, m > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as *const dyn Fn(u8) < q, m > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as extern Word<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as $fn(u8) -> Result<u8, u16>);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.load(Ordering::Acquire as &dyn for<'a> Tr<'a, u8>);", &[(2, "Ordering::Acquire", "load")], &[]),
    ("x.store(v, Ordering::Release as &dyn for<'a Tr<'a, u8>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as &dyn r#for<'a> Tr<'a, u8>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release as &dyn for<'a> Tr <= n, m > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release as &dyn for<'a> Tr <<= n, m > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as a::$m::Word<u8, u16>);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as $t<u8, u16>);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as a::$t<u8, u16>);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as $($m::)* Word<u8, u16>);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == p as *const dyn Fn::$t < q, m > 0);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as $m::Word <= n, m > 0);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as $m::Word <<= n, m > 0);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as <T> $crate::Word<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(a as Word<u8, u16>, Ordering::Release as a::B<u8>::C<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as Word<u8, u16> as a::B<u8>::C<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release == o && p as a::B<u8> < n);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as a::B <<= c>::D<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as extern fn(u8) -> Result<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as unsafe fn(u8) -> Result<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as extern r\"C\" fn(u8) -> Result<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as extern 0 fn(u8) -> Result<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as extern b\"C\" fn(u8) -> Result<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as extern \"C\"bad fn() -> Result<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as extern \"C\"bad fn(u8) -> Result<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as extern r#\"C\"#bad fn() -> Result<u8, u16>);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as &dyn Fn::(u8) -> Result<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as fn(u8) -> &'a Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as fn(u8) -> <T as Tr>::Out<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as &dyn for<'a> <T as Tr>::Out<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release == o && f as fn(u8) < n);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(Ordering::Release == o && f as fn(u8) + n < m, v > 0);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release as fn(u8) -> Word<u8> | a, b | c);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(o == Ordering::Release && f as fn() -> Result<u8, u16> == g && stop as fn() -> ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as &dyn Fn() -> ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as unsafe extern \"C\" fn() -> ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as fn() -> ! << n < m, v >> ::e::K);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release as fn(u8) -> ! | a, b | c);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && !|a, b| a < b);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(Ordering::Release == o && !<T as Tr<u8, u16>>::FLAG);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(Ordering::Release == o && !<Flag<u8, u16>>::SET);", &[(2, "Ordering::Release", "store")], &[]),
    ("a.load(if Ordering::Acquire == o && $($prefix)as* !<Tag<u8, u16>>::FLAG { o } else { Ordering::Relaxed });", &[], &["Ordering::Acquire in a load call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("a.load(if Ordering::Acquire == o && $($prefix)as* !|p, q| p { o } else { Ordering::Relaxed });", &[], &["Ordering::Acquire in a load call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("a.load(if Ordering::Acquire == o && !<Tag<u8, u16>>::FLAG { o } else { Ordering::Relaxed });", &[(2, "Ordering::Acquire", "load")], &[]),
    ("a.load(if Ordering::Acquire == o && $prefix as* !<Tag<u8, u16>>::FLAG { o } else { Ordering::Relaxed });", &[], &["Ordering::Acquire in a load call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("a.load(if Ordering::Acquire == o && ($prefix)as* !<Tag<u8, u16>>::FLAG { o } else { Ordering::Relaxed });", &[], &["Ordering::Acquire before the last argument of load hides its site from the matcher"]),
    ("a.load(if Ordering::Acquire == o && $($prefix)as !<Tag<u8, u16>>::FLAG { o } else { Ordering::Relaxed });", &[], &["Ordering::Acquire in a load call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("a.load(if Ordering::Acquire == o && $($prefix)as* const Tag<u8, u16> { o } else { Ordering::Relaxed });", &[], &["Ordering::Acquire in a load call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as ::$crate::Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as a::$crate::Word<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as $crate<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as &$lt Word<u8, u16>);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as extern $abi fn(u8) -> Result<u8, u16>);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as fn $p -> Result<u8, u16>);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as $t);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as $t as u8);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(if Ordering::Release == $o && break $l |_: fn() -> !| {} { 0 } else { 1 }, Tail | $o);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(break $l |_: u8,| Ordering::Release, match 1 | 2 { _ => Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange(break $l |a: u8, b: u8| a, 0, Ordering::SeqCst, Ordering::Relaxed);", &[], &["Ordering::SeqCst in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as fn() -> ! $($x)* < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as for $($b)* fn() -> ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as $($m)&&* | a, b | c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as $($m)||* | a, b | c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as $($m)==+ < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as $($m)+=* < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange(p as $($m)&&* | a, b | c, Ordering::AcqRel, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as $($m)* T as Tr>::Out<u8> < a && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as <T as Tr>::Out<u8> < a && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && $($a $b $c)as* ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop $(as $t)* < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && $($v as)+ $t<u8> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as $($m)* u8> < a && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t <= limit && !<Flag<u8, u16>>::SET, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && $($m)* < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release $($m)* | a, b | c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(n != n, $($m)* | Ordering::Release, (q) || <P<u8, u16>>::K);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p $k T<u8> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && W $k <u8> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release $(, $rest)*);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, $m::Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, a::$m::Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, $o::Release);", &[], &["Release outside an Ordering:: path hides its site from the matcher"]),
    ("x.store(v, Ordering::$v);", &[], &[]),
    ("x.store(v as $t, (Ordering::Release));", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.store(v as $t, !Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t, &Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("$x.store(v, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("$x.store(v as $t, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.$m(v, Ordering::Release);", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.$m(v as $t, Ordering::Release);", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.compare_exchange(a, b, Ordering::AcqRel $(, $mid)*, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange($a, $b, Ordering::AcqRel, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange($a, $b, Ordering::AcqRel, Ordering::Acquire,);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| v as $t);", &[], &["Ordering::AcqRel in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_update(Ordering::AcqRel $(, $x)*, Ordering::Acquire, f);", &[], &["Ordering::AcqRel in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_update($($x),* Ordering::AcqRel, Ordering::Acquire, f);", &[], &["Ordering::AcqRel in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v $t, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store($($v)*, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t, Ordering::Release,);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t, r#Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t, $crate::Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t, ::core::sync::atomic::Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t <= limit, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t<u8> || w, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(p as fn $p -> ! || q, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t, o == Ordering::Release && !<Flag<u8, u16>>::SET);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v $c Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release $c v);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.swap($a, Ordering::AcqRel);", &[], &["Ordering::AcqRel in a swap call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.load($($skip)* Ordering::Acquire);", &[], &["Ordering::Acquire in a load call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t<u8, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == || -> u8 $b, if c { o } else { p });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("loop { x.store(Ordering::Release == continue | a, b | c); }", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("loop { x.store(Ordering::Release == break | a, b | c); }", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(Ordering::Release == return | a, b | c);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v as $t | flag, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(if v as $t < limit { a } else { b }, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t > !<Flag<u8, u16>>::SET, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(p as $t<u8> << <P<u8, u16>>::K, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as fn $p -> ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as fn() -> ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as $t<u8> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as T<u8> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release as fn $p -> ! | a, b | c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as extern $abi fn() -> ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as &$lt Word<u8> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as &'a Word<u8> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release as $($m::)+ Word<u8> | a, b | c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as $($m::)* Word<u8> | a, b | c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as m::Word<u8> | a, b | c);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release as $($m)* | a, b | c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as $($m)+ | a, b | c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as $($m)? | a, b | c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as $($m)* < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(p as $($m)+ * <P<u8, u16> as Tr>::K | Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as fn() $(-> $r)* < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as fn() $(-> $r)? < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as fn() $arrow ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as &dyn Fn $p -> Word<u8> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && stop as unsafe $q fn() -> ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as fn $p -> ! #[a] |a, b| c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(p as &dyn $t(u8) -> W<u8> << Ordering::Release < w as u8, q >> ::K - w as u8);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as $t<<T>::Out> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as $t<<T as Tr>::Out> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(p as $t < q as u8, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(p as fn $p -> W<u8> | n || Ordering::Release == o, k | m);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(p as $t<u8> | n || Ordering::Release == o, k | m);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(p as fn $p -> ! | n || Ordering::Release == o, k | m);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(p as fn() -> W<u8> | n || Ordering::Release == o, k | m);", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as $t<u8> || q);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t, o == Ordering::Release && a > |a, b| c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t == !<Flag<u8, u16>>::SET, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as $t == |a, b| a);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(p as $t<u8, u16> < (q), !<Flag<u8, u16>>::SET, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(p as $t<u8> == (q), !<Flag<u8, u16>>::SET, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as $t<u8, u16> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && p as fn $p -> ! & !<Flag<u8, u16>>::SET);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as fn $p -> <T as Tr>::Out);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as $($m::)* <T as Tr>::Out);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as $($m::)* <Pair<u8, u16> as Tr>::Out);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t as u64, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t * 2, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t & mask, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t * $n, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t + 1, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t - 1, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t == w, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store((v as $t).min(w), Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v as $t[0], Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_update(set as $t, fetch, |v| Some(v));", &[], &[]),
    ("x.fetch_update(Ordering::AcqRel as $t, Ordering::Acquire, |v, w| Some(v));", &[], &["Ordering::AcqRel in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t, if a < b { Ordering::Relaxed } else { Ordering::Release });", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.compare_exchange(a as $t, b, Ordering::AcqRel, Ordering::Relaxed);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange(p as $($m)* | a, b | c, Ordering::AcqRel, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange(p as u8 | a, b | c, Ordering::AcqRel, Ordering::Acquire);", &[(2, "Ordering::AcqRel", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.fetch_update(Ordering::AcqRel as $($m)* | a, b | c, Ordering::Acquire, f);", &[], &["Ordering::AcqRel in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_update(Ordering::AcqRel as u8 | a, b | c, Ordering::Acquire, f);", &[(2, "Ordering::AcqRel", "rmw"), (2, "Ordering::Acquire", "unread")], &[]),
    ("a.load(if Ordering::Acquire == o && $($prefix)as* Tag<u8, u16> { o } else { Ordering::Relaxed });", &[], &["Ordering::Acquire in a load call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("a.load(if Ordering::Acquire == o && $($prefix)as* fn() -> Tag<u8, u16> { o } else { Ordering::Relaxed });", &[], &["Ordering::Acquire in a load call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && $($prefix)as* Tag<u8, u16>::K);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && $($prefix)as* fn() -> ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && $($prefix)as+ Word<u8> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && $($prefix)as* < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("a.load(if Ordering::Acquire == o && $($prefix)as* <Tag<u8, u16>>::FLAG { o } else { Ordering::Relaxed });", &[], &["Ordering::Acquire in a load call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as Word<u8> #[a] |a, b| c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as Word<u8> #[a] |a, b| c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as fn() -> ! #[a] |a, b| c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as Word<u8> #[a] |a, b);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release == o && $($prefix)as* ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed });", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release $(, $v)*);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange(p as $t<u8> < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { p }, Ordering::AcqRel, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange(stop as fn $p -> ! < other && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { p }, Ordering::AcqRel, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| Some(v as $t + 1));", &[(2, "Ordering::AcqRel", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.store(v as $t, a < b && o == Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store($v << 1, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store($a < $b, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| v + $n);", &[], &["Ordering::AcqRel in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, \"a, b\", Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store('a: { break 'a v }, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(if let A | B = v { 1 } else { 2 }, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v as for<'a, 'b> fn(&'a u8, &'b u8) as usize, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(|a, b| -> W<u8, u16> { c }, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v::<u8, u16>(), Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(|| $k W<u8, u16> { c }, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(a == Ordering::Release $(, $v)*);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.swap(Ordering::AcqRel $(, $v)+);", &[], &["Ordering::AcqRel in a swap call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange($($a),*, Ordering::AcqRel, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(f($($a),*), Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v as $t > x, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t >= x, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t >> n, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t <<= n, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t |= n, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(Ordering::Release as fn $p -> ! |= a, b | c);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v, Ordering::Release as <W<u8, u16> as Tr>::Out);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as &dyn Tr<u8, u16>);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(|(A | B), c| d, Ordering::Release);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v as $t << 2, Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("loop { x.store(Ordering::Release == o && continue < q && n < limit, if n >> ::core::primitive::u8::MIN == 0 { o } else { Ordering::Relaxed }); }", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("loop { x.store(Ordering::Release == return | a, b | c); }", &[(2, "Ordering::Release", "store")], &[]),
    ("x.compare_exchange_weak(p as $($m)* | a, b | c, Ordering::AcqRel, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange_weak call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange_weak call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange_weak(p as $($m)* | a, b | c, o == Ordering::AcqRel, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange_weak call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange_weak call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.other(Ordering::Release as fn $p -> ! | a, b | c);", &[(2, "Ordering::Release", "unread")], &[]),
    ("x.compare_exchange($a, $b, Ordering::AcqRel as $t, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange($a, $b, Ordering::AcqRel, Ordering::Acquire as $t);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_update(Ordering::AcqRel, Ordering::Acquire as $t, f);", &[], &["Ordering::AcqRel in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_update(Ordering::AcqRel as $t, Ordering::Acquire, f);", &[], &["Ordering::AcqRel in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_update($a, Ordering::AcqRel, Ordering::Acquire);", &[], &["Ordering::AcqRel in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_add(v as $t, Ordering::AcqRel);", &[], &["Ordering::AcqRel in a fetch_add call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("a.load($($skip),* Ordering::Acquire);", &[], &["Ordering::Acquire in a load call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t, Ordering::Release, w);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as $t, crate::sync::Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.compare_exchange($a, Ordering::AcqRel, b | c, Ordering::Acquire);", &[], &["Ordering::AcqRel in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.fetch_update(Ordering::AcqRel, v as $t, Ordering::Acquire);", &[], &["Ordering::AcqRel in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher", "Ordering::Acquire in a fetch_update call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("x.store(v as\n        $t, w ==\n        Ordering::Release);", &[], &["Ordering::Release in a store call whose arguments the matcher cannot split beside the macro fragment on line 3 hides its site from the matcher"]),
    ("x.store(0, if Ordering::Release == order && match || -> Tag::<{ 1 }, 2> { Tag } { _ => true } { order } else { Ordering::Relaxed });", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(0, if Ordering::Release == order && match || -> Tag::<1, 2> { Tag } { _ => true } { order } else { Ordering::Relaxed });", &[(2, "Ordering::Release", "store")], &[]),
    ("s.store(Ordering::Release as u64 + if let | 10.. | 0 = n { 1 } else { 2 }, if a | b == 0 { Ordering::Relaxed } else { fallback });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("s.store(Ordering::Release as u64 + if let | 10 | 0 = n { 1 } else { 2 }, if a | b == 0 { Ordering::Relaxed } else { fallback });", &[], &["Ordering::Release before the last argument of store hides its site from the matcher"]),
    ("x.compare_exchange(if let | 0.. | -1 = n { 1 } else { 0 }, 1 | 2, Ordering::SeqCst, Ordering::Acquire);", &[(2, "Ordering::SeqCst", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.compare_exchange(if let 1.. | 0 = n { 1 } else { 0 }, 1 | 2, Ordering::SeqCst, Ordering::Acquire);", &[(2, "Ordering::SeqCst", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.compare_exchange(if let 1 | 0 = n { 1 } else { 0 }, 1 | 2, Ordering::SeqCst, Ordering::Acquire);", &[(2, "Ordering::SeqCst", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.compare_exchange(if let f = |a: u64, b: u64| a + b { f(0, 1) } else { 0 }, 1, Ordering::SeqCst, Ordering::Acquire);", &[(2, "Ordering::SeqCst", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.compare_exchange(for _ in it {}, |a, b| a + b, Ordering::SeqCst, Ordering::Acquire);", &[(2, "Ordering::SeqCst", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.store(v, Ordering::Release as *const &'a <Pair<u8, u16> as Tr>::Out);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.store(v, Ordering::Release as *const <Pair<u8, u16> as Tr>::Out);", &[(2, "Ordering::Release", "store")], &[]),
    ("x.compare_exchange(#[cfg(all())] |a, b| a + b, 1, Ordering::SeqCst, Ordering::Acquire);", &[], &["Ordering::SeqCst in a compare_exchange call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher"]),
    ("x.compare_exchange(#[cfg(all())] #[allow(unused)] |a, b| a + b, 1, Ordering::SeqCst, Ordering::Acquire);", &[], &["Ordering::SeqCst in a compare_exchange call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher", "Ordering::Acquire in a compare_exchange call whose arguments the matcher cannot count beside the attribute on line 2 hides its site from the matcher"]),
    ("x.compare_exchange(|a, b| a + b, 1, Ordering::SeqCst, Ordering::Acquire);", &[(2, "Ordering::SeqCst", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
    ("x.compare_exchange({ a } | b, c | d, Ordering::SeqCst, Ordering::Acquire);", &[(2, "Ordering::SeqCst", "rmw"), (2, "Ordering::Acquire", "load")], &[]),
];

#[rustfmt::skip]
const FENCE_ROWS: &[AngleRow] = &[
    ("if ready() { settle(); }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("#[allow(unused)]\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("loop {}\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if ready() { settle(); }\n    <T as Gate> ::fence();", &[(3, "<T as Gate> ::fence();", "fence")], &[]),
    ("settle();\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("S { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("a[0] < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("f(a) < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("match m { X =>::std::sync::atomic::fence(Ordering::SeqCst), _ => {} }", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("match m { X => ::std::sync::atomic::fence(Ordering::SeqCst), _ => {} }", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("if low << [1_u32; 1][0] > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("if low < < [1_u32; 1][0] > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "< [1_u32; 1][0] > ::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("if low << 3 == high && () > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("if low < < 3 == high && () > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "< 3 == high && () > ::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("let _ = Outcome { barrier: <T as Gate> ::fence() };", &[(2, "<T as Gate> ::fence()", "fence")], &[]),
    ("let _ = Outcome { barrier: <T as Gate>::fence() };", &[(2, "<T as Gate>::fence()", "fence")], &[]),
    ("let _ = Outcome { barrier <T as Gate> ::fence() };", &[(2, "::fence()", "fence")], &[]),
    ("'done: loop { break 'done <T as Gate> ::fence(); }", &[(2, "<T as Gate> ::fence();", "fence")], &[]),
    ("'done: loop { break 'done <T as Gate>::fence(); }", &[(2, "<T as Gate>::fence();", "fence")], &[]),
    ("'done: loop { break done <T as Gate> ::fence(); }", &[(2, "::fence();", "fence")], &[]),
    ("if Tag::<0> < bound && () > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("if Tag::<0> == < bound && () > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "< bound && () > ::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("stringify!(< (1 < 2); marker >> ::std::sync::atomic::fence(Ordering::SeqCst));", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("stringify!(< (1 < 2) marker >> ::std::sync::atomic::fence(Ordering::SeqCst));", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("relay!($ \"tag\"                                                                                                                                                                                                                  std::sync::atomic::fence(Ordering::SeqCst););", &[(2, "std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("relay!($ std::sync::atomic::fence(Ordering::SeqCst););", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("<[u8; 4 >> 1] as Gate> ::fence();", &[(2, "<[u8; 4 >> 1] as Gate> ::fence();", "fence")], &[]),
    ("<[u8; 4 >> 1] as Gate>::fence();", &[(2, "<[u8; 4 >> 1] as Gate>::fence();", "fence")], &[]),
    ("<[u8; 4] as Gate> ::fence();", &[(2, "<[u8; 4] as Gate> ::fence();", "fence")], &[]),
    ("low < high && () >::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("low < high && () > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("relay!(< Tag, [u8; 1] > ::std::sync::atomic::fence(Ordering::SeqCst));", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("relay!(< Tag, Other > ::std::sync::atomic::fence(Ordering::SeqCst));", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("relay!(< Tag > ::std::sync::atomic::fence(Ordering::SeqCst));", &[(2, "< Tag > ::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("let _ = stringify!(fn fence_pin);\n    let _ = core::hint::black_box(|| {});\n    S::fence_pin();", &[(4, "S::fence_pin();", "fence")], &[]),
    ("let _ = core::hint::black_box(|| {});\n    S::fence_pin();", &[(3, "S::fence_pin();", "fence")], &[]),
    ("<Result<u8, u16> as Pick>::fence();", &[(2, "<Result<u8, u16> as Pick>::fence();", "fence")], &[]),
    ("f as fn() -> ! < n && () > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("p as a::B<u8>::C<u8, u16>::fence();", &[(2, "a::B<u8>::C<u8, u16>::fence();", "fence")], &[]),
    ("f as fn(u8) -> Word<u8, u16>::fence();", &[(2, "Word<u8, u16>::fence();", "fence")], &[]),
    ("p as &dyn for<'a> Tr<'a, u8>::fence();", &[(2, "Tr<'a, u8>::fence();", "fence")], &[]),
    ("p as $m::Word<u8, u16>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if a == b as fn() -> ! {} ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if a == (b as fn() -> !) {} ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("x.store(stop as fn $p -> ! < other && n < limit, if n >> ::std::sync::atomic::fence(Ordering::SeqCst) { o } else { o });", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("x.store(stop as fn() -> ! < other && n < limit, if n >> ::std::sync::atomic::fence(Ordering::SeqCst) { o } else { o });", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("$($s)? <A>::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("$head <W>::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = $op <Q>::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("$($head)* >::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("<$($t);*>::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = $n; <A>::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = n; <A>::fence(Ordering::SeqCst);", &[(2, "<A>::fence(Ordering::SeqCst);", "fence")], &[]),
    ("$x.store(n $(< 1 && n < 1, if 1 > 0 && ($rhs) > ::std::sync::atomic::fence(Ordering::SeqCst) { Ordering::Relaxed } else { Ordering::Relaxed })+);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("x $(::std::sync::atomic::fence($o))?;", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("$($a)* fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("$($a)* ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("$($a)*; fence(Ordering::SeqCst);", &[(2, "fence(Ordering::SeqCst);", "fence")], &[]),
    ("$($a);* fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("$($head);* ::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("$($head)*; ::fence(Ordering::SeqCst);", &[(2, "::fence(Ordering::SeqCst);", "fence")], &[]),
    ("std::sync::atomic::fence($(Ordering::SeqCst $tail)?);", &[(2, "std::sync::atomic::fence($(Ordering::SeqCst $tail)?);", "fence")], &[]),
    ("std::sync::atomic::fence(order(Ordering::SeqCst));", &[(2, "std::sync::atomic::fence(order(Ordering::SeqCst));", "fence"), (2, "Ordering::SeqCst", "unread")], &[]),
    ("fn fence_park<$($tail)*>() {} let _ = 1; S::fence_park(0u8);", &[(2, "S::fence_park(0u8);", "fence")], &[]),
    ("fn fence_park<T>() {} let _ = 1; S::fence_park(0u8);", &[], &[]),
    ("$($m)?!{ fn fence_park() {} } let _ = 1; S::fence_park();", &[(2, "S::fence_park();", "fence")], &[]),
    ("$m!{ fn fence_park() {} } let _ = 1; S::fence_park();", &[(2, "S::fence_park();", "fence")], &[]),
    ("let _ = $($v)? * !{ fn fence_park() {} 0u8 }; S::fence_park();", &[], &[]),
    ("let _ = $v * !{ fn fence_park() {} 0u8 }; S::fence_park();", &[], &[]),
    ("let _ = $($b &&)? !{ fn fence_park() {} false }; S::fence_park();", &[(2, "S::fence_park();", "fence")], &[]),
    ("fn fence_park() {} let _ = 1; S::fence_park();", &[], &[]),
    ("{ (fn fence_park() {}) => () } let _ = 1; S::fence_park();", &[], &[]),
    ("macro_rules! first { (fn fence_park() {}) => { () }; } let _ = 1; S::fence_park();", &[(2, "S::fence_park();", "fence")], &[]),
    ("macro_rules! later { (a) => { () }; (fn fence_park() {}) => { () }; } let _ = 1; S::fence_park();", &[(2, "S::fence_park();", "fence")], &[]),
    ("let _ = [$a; fence(Ordering::SeqCst)];", &[(2, "fence(Ordering::SeqCst)", "fence")], &[]),
    ("'l: loop { continue 'l < q && n < m >> ::std::sync::atomic::fence(Ordering::SeqCst); }", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("'l: loop { break 'l < q && n < m >> ::std::sync::atomic::fence(Ordering::SeqCst); }", &[(2, "< q && n < m >> ::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("let _ = p as &'a <Q>::R < n >> ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("<T $(as Tr>::acquire_fence($x))?;", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = [$a fence(Ordering::SeqCst)];", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = stringify!($($a)*; fence(Ordering::SeqCst));", &[(2, "fence(Ordering::SeqCst)", "fence")], &[]),
    ("$in fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("$x $($dot)* fetch_fence($v, Ordering::Release);", &[(2, "Ordering::Release", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("a.fetch_fence($v, Ordering::Release);", &[], &["a fence called as a method hides the sites it names from the matcher", "Ordering::Release in a fetch_fence call whose arguments the matcher cannot split beside the macro fragment on line 2 hides its site from the matcher"]),
    ("$(std::sync::atomic::fence($o);)*", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("$(::std::sync::atomic::fence(Ordering::SeqCst);)*", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = $n + fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = n + fence(Ordering::SeqCst);", &[(2, "fence(Ordering::SeqCst);", "fence")], &[]),
    ("f($v, std::sync::atomic::fence(Ordering::SeqCst));", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("f(v, std::sync::atomic::fence(Ordering::SeqCst));", &[(2, "std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("break $l <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("break 'l <T as Gate>::fence();", &[(2, "<T as Gate>::fence();", "fence")], &[]),
    ("$(n += 1; std::sync::atomic::fence($o);)*", &[(2, "std::sync::atomic::fence($o);", "fence")], &[]),
    ("let _ = $x + $fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if $c { n += 1 } std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = $n; std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("$(fn fence_park() { })* ; S::fence_park();", &[(2, "S::fence_park();", "fence")], &[]),
    ("fn fence_park() { } let _ = $n; S::fence_park();", &[], &[]),
    ("::std::sync::atomic::fence(Ordering::SeqCst) ;", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("std::sync::atomic::fence(#[cfg(test)] pick({ a }, b), Ordering::SeqCst);", &[(2, "std::sync::atomic::fence(#[cfg(test)] pick({ a }, b), Ordering::SeqCst);", "fence")], &[]),
    ("match n { 10.. | 0 => <T as Gate>::fence(), 1 | 2 => settle(), _ => {} }", &[(2, "<T as Gate>::fence()", "fence")], &[]),
    ("match n { 10.. => <T as Gate>::fence(), 1 => settle(), _ => {} }", &[(2, "<T as Gate>::fence()", "fence")], &[]),
    ("match m { | M::A => <T as Gate>::fence(), | M::B => settle() }", &[(2, "<T as Gate>::fence()", "fence")], &[]),
    ("match m { M::A => <T as Gate>::fence(), M::B => settle() }", &[(2, "<T as Gate>::fence()", "fence")], &[]),
    ("match m { | M::A | M::B => <T as Gate>::fence(), _ => {} }", &[(2, "<T as Gate>::fence()", "fence")], &[]),
    ("f({ a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst));", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = [{ a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst)];", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("f(|| { { b() } <T as Gate>::fence() });", &[(2, "<T as Gate>::fence()", "fence")], &[]),
    ("if let S { a } = x { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("for S { a } in it { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if ready { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if x == Tag::<u8> { b() } <T as Gate>::fence();", &[(2, "<T as Gate>::fence();", "fence")], &[]),
    ("match n { | 0 if <T as Gate>::fence() | ready => (), _ => () }", &[(2, "<T as Gate>::fence()", "fence")], &[]),
    ("match n { 0 if <T as Gate>::fence() | ready => (), _ => () }", &[(2, "<T as Gate>::fence()", "fence")], &[]),
    ("match n { 10.. | 0 if <T as Gate>::fence() || ready => (), _ => () }", &[(2, "<T as Gate>::fence()", "fence")], &[]),
    ("match n { 0 if <T as Gate>::fence() || ready => (), _ => () }", &[(2, "<T as Gate>::fence()", "fence")], &[]),
    ("if match m { _ => true } { a() } else { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if let Some(x) = match y { _ => z } { a() } else { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if a { b() } else if match m { _ => true } { c() } else { d() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("for i in 0.. { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("for i in 0..n { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if x as _ { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if x == tag { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("::a::m! { a }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("a::m! { a }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("::a::m!(x);\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("#[allow(unused)] if a { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("#![allow(unused)] { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("pub(crate) fn inner() {}\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    // The compiler rejects an `extern` block without `unsafe` in the 2024 edition; the reader reads
    // the tokens as it reads the `unsafe extern` row.
    ("extern \"C\" { fn g(); }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("const { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("impl P {}\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("trait Q {}\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("mod r {}\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("enum E { A }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if n == 0 { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if f()? { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if a { b() } else if let S { c } = d { e() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("fn g() -> ! { if a { b() } <T as Gate>::fence(); loop {} }", &[(2, "<T as Gate>::fence();", "fence")], &[]),
    ("if match m { _ => low } < high && c > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("for i in 0.. { b() }\n    W::acquire_fence();", &[(3, "W::acquire_fence();", "fence")], &[]),
    ("for i in 0.. { b() }\n    let low = Guard { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(3, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if a == b + { c }\n    W::acquire_fence();", &[(3, "W::acquire_fence();", "fence")], &[]),
    ("if a == b + { c } <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("::a::S { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("union = { low } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("m! { { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst) }", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("relay! { { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst) }", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = !{ macro_rules = { 0u8 } < 1 && () > ::std::sync::atomic::fence(Ordering::SeqCst) };", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if let _make = || -> Flag::<u8> { Flag(0) } {} else {} <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if match || -> bool { true } { _ => 0 } < 1 && () > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if for <() as P>::UNIT in [()] {} < () && () > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules! t { ($vis:vis) => { $vis union U { bits: u8 } <T as Gate>::fence(); } }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules! t { ($m:ident) => { $m! {} <() as Gate>::fence(); } }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if return 0..{ 1 } {} else {} <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules! t { () => { { low } < high && ok > ::std::sync::atomic::fence(Ordering::SeqCst) }; }", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("<T as Gate>::fence();", &[(2, "<T as Gate>::fence();", "fence")], &[]),
    ("#[allow(unused)] <T as Gate>::fence();", &[(2, "<T as Gate>::fence();", "fence")], &[]),
    ("if a { b() } ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("let _ = { low } < high && ok > other();", &[], &[]),
    ("macro_rules! t { () => { $crate::m! { a } <T as Gate>::fence(); } }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules! t { ($vis:vis) => { $vis fn g() {} <T as Gate>::fence(); } }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = || -> ! { if a { b() } <T as Gate>::fence(); loop {} };", &[(2, "<T as Gate>::fence();", "fence")], &[]),
    ("let _ = !{ if a { b() } <T as Gate>::fence(); true };", &[(2, "<T as Gate>::fence();", "fence")], &[]),
    ("if a { b() } else if c { d() } else { e() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("match m { _ => {} }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("while a { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("{ b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("unsafe { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("'a: loop { break 'a; }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("fn inner<T: Tr<{ 1 }>>() {}\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("struct P { a: u8 }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("struct Q;\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("macro_rules! m { () => {} }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("let a = { low } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("m! { a }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("relay!(a);\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("union U { a: u8 }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("{ #![allow(unused)] <T as Gate>::fence(); }", &[(2, "<T as Gate>::fence();", "fence")], &[]),
    ("/// doc\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("{\n    //! note\n    <T as Gate>::fence();\n    }", &[(4, "<T as Gate>::fence();", "fence")], &[]),
    ("/// doc\n    fn inner() {}\n    <T as Gate>::fence();", &[(4, "<T as Gate>::fence();", "fence")], &[]),
    ("x as Wrap<u8>::fence();", &[(2, "Wrap<u8>::fence();", "fence")], &[]),
    ("stringify!(< (1 < 2); marker > ::std::sync::atomic::fence(Ordering::SeqCst));", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("stringify!(< (1 < 2) marker > ::std::sync::atomic::fence(Ordering::SeqCst));", &[(2, "< (1 < 2) marker > ::std::sync::atomic::fence(Ordering::SeqCst)", "fence")], &[]),
    ("if a { b() } else { c() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("while let Some(v) = it.next() { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("'a: { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("unsafe extern \"C\" { fn g(); }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if a || b { c() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if x as u8 == 0 { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if a { b() } < T > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "< T > ::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("let _ = v; loop {}\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("let _ = $v; loop {}\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("async { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("async move { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("async { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = if a { b } else { c } < d;", &[], &[]),
    ("let _ = Outcome { barrier: x } < y;", &[], &[]),
    ("f({ a } < b);", &[], &[]),
    ("let _ = if a { b } else { c } < d && e > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = Outcome { barrier: x } < y && e > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if return 0..{ 1 } < x && y > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if break S { a } < x && y > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if let _make = || -> Flag::<u8> { Flag(0) } < x && y > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("match x { A => { a } <T as Gate>::fence(), _ => () }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("m! { if a { b() } <T as Gate>::fence(); }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("m!(if a { b() } <T as Gate>::fence(););", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("m!({ if a { b() } <T as Gate>::fence(); });", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = relay!({ { low } < high && ok > ::std::sync::atomic::fence(Ordering::SeqCst) });", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules! t { () => { settle(); if a { b() } <T as Gate>::fence(); } }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules! t { () => { fn g() { if a { b() } <T as Gate>::fence(); } } }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if |a { c() } <T as Gate>::fence() | x;", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if self.ready() { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if Self::READY { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if crate::ready() { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if super::ready() { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("while true { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if false { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if ready().await { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if unsafe { ready() } { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if move || true { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if x as &dyn Tr == y { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if x as impl Tr { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if a where b { c() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if x as fn() == y { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if x as *const u8 == p { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if const { true } { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if static || true { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("'l: loop { if break 'l true { b() } <T as Gate>::fence(); }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("loop { if break == x { b() } <T as Gate>::fence(); }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("loop { while continue == x { b() } <T as Gate>::fence(); }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if return true { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if yield == x { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("|| { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("|| { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("move || { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("move || { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("|x| { x }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("|x| { x } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("static || { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("static || { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("gen { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("gen { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("try { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("try { a } < b && c > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("move { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules = { 0u8 } < 1 && () > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules! t { ($c:expr) => { if $c { b() } <T as Gate>::fence(); } }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules! t { ($b:block) => { loop $b <T as Gate>::fence(); } }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules! t { ($($s:stmt;)*) => { $($s;)* loop {} <T as Gate>::fence(); } }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules! t { ($v:expr) => { let _ = $v; loop {} <T as Gate>::fence(); } }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("for mut i in 0..n { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("if let ref v = x { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("macro_rules! t { { if a { b() } <T as Gate>::fence(); } => {}; }", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if a { b() }\n    #[cfg(test)] let v = x + { c } < d && e > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(3, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if a { b() }\n    #[cfg(test)]\n    probe();\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if a { b() }\n    #[cfg(not(test))]\n    probe();\n    <T as Gate>::fence();", &[(5, "<T as Gate>::fence();", "fence")], &[]),
    ("macro_rules = if unsafe { ready() } {} < d && e > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules = match { () } { _ => true } < false || () > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules = { 0u8 }; { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
    ("#[cfg(test)] let _ = match { 0 } { _ => 0 } < 1 && () > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if x { y() }\n    #[cfg(test)] let _ = if a { 1 } else { 2 } < d && e > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(3, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("#[cfg(test)] probe();\n    settle();\n    if a { b() }\n    <T as Gate>::fence();", &[(5, "<T as Gate>::fence();", "fence")], &[]),
    ("#[cfg(test)] fn probe() {}\n    if a { b() }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("if x.match { _ => low } < high && ok > ::std::sync::atomic::fence(Ordering::SeqCst) {}", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("match x { m! {} if g => S { a } < d && e > ::std::sync::atomic::fence(Ordering::SeqCst), _ => false }", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("match x { m! {} if S { a } < d && e > ::std::sync::atomic::fence(Ordering::SeqCst) => true, _ => false }", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules != b && { c } < d && e > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("macro_rules!() + { 1 } < 3 && () > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("#[relay({ { low } < high && ok > ::std::sync::atomic::fence(Ordering::SeqCst) })] fn g() {}", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("#[note { if a { b() } <T as Gate>::fence(); }] fn g() {}", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("match break S { a } < d && e > ::std::sync::atomic::fence(Ordering::SeqCst) { _ => {} }", &[(2, "Ordering::SeqCst", "unread")], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("match unsafe { a } { _ => 0 }\n    <T as Gate>::fence();", &[], &["a fence callee the matcher cannot delimit hides the sites it names from the matcher"]),
    ("let _ = (if a { b } else { c }) < d && e > ::std::sync::atomic::fence(Ordering::SeqCst);", &[(2, "::std::sync::atomic::fence(Ordering::SeqCst);", "fence")], &[]),
    ("if (unsafe { true }) { b() }\n    <T as Gate>::fence();", &[(3, "<T as Gate>::fence();", "fence")], &[]),
];

#[test]
fn a_block_that_leads_a_diagnostic_argument_is_an_operand() {
    for text in [
        "fn f() {\n    assert!({ a } | b, \"x {}\", c | d);\n}\n",
        "fn f() {\n    assert! { { a } | b, \"x {}\", c | d }\n}\n",
    ] {
        assert_eq!(
            crate::orderings::sources::diagnostic_sites(text),
            Ok(vec![("x {}".to_owned(), 2)]),
            "{text:?}"
        );
    }
}
