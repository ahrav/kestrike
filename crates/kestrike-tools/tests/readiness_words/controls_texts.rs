//! Control cases of `sentences`, `passages`, `links` and `table_lines`; each test supplies its own
//! input text.

use super::{links, passages, sentences, table_lines};

#[test]
fn sentences_cut_behind_a_closing_mark_outside_code_spans_and_link_destinations() {
    assert_eq!(
        sentences("`a. b`: [x](RB-x.md#a. b). Two. Three"),
        ["`a. b`: [x](RB-x.md#a. b).", "Two.", "Three"]
    );
    assert_eq!(
        sentences("`a? b`: [x](RB-x.md#a! b)? Two! Three?! Four"),
        ["`a? b`: [x](RB-x.md#a! b)?", "Two!", "Three?!", "Four"]
    );
    assert_eq!(
        sentences("[One?](RB-x.md) Two.) **Three!** \"Four?\" v1.2 holds. `a.` b"),
        [
            "[One?](RB-x.md)",
            "Two.)",
            "**Three!**",
            "\"Four?\"",
            "v1.2 holds.",
            "`a.` b"
        ]
    );
    assert_eq!(
        sentences(
            "\u{dc}n\u{eb} `\u{e4}. b` ok. [x](RB-\u{e9}.md#\u{e4}. b)! Zw\u{e9}i? Dr\u{eb}i"
        ),
        [
            "\u{dc}n\u{eb} `\u{e4}. b` ok.",
            "[x](RB-\u{e9}.md#\u{e4}. b)!",
            "Zw\u{e9}i?",
            "Dr\u{eb}i"
        ]
    );
    assert_eq!(
        sentences("\u{e9}\u{e9}. `\u{fc}?` \u{e4}! **\u{f6}.** end"),
        ["\u{e9}\u{e9}.", "`\u{fc}?` \u{e4}!", "**\u{f6}.**", "end"]
    );
    assert_eq!(sentences("a](b. c](d! e"), ["a](b.", "c](d!", "e"]);
}

#[test]
fn passages_are_runs_of_lines_and_each_table_line_alone() {
    assert_eq!(
        passages("one\r\ntwo\u{1c}three\n|pipe  row\n  | indented pipe\n\n   \nend  of\ttext"),
        [
            "one two three",
            "|pipe row",
            "| indented pipe",
            "end of text"
        ]
    );
    assert_eq!(
        passages("Intro  line\ncontinues here\n\n| `a` | b |\n| `c` | d |\nafter table\n"),
        [
            "Intro line continues here",
            "| `a` | b |",
            "| `c` | d |",
            "after table"
        ]
    );
    assert_eq!(passages(""), [] as [&str; 0]);
    assert_eq!(passages("\n\n|\n"), ["|"]);
    assert_eq!(
        passages("prose\u{2028}| pipe\nmore\u{1c}|b\rtail"),
        ["prose", "| pipe", "more", "|b", "tail"]
    );
    assert_eq!(
        passages("a\r| b\u{85}c\u{2029}| d"),
        ["a", "| b", "c", "| d"]
    );
}

fn pairs(found: &[(&str, &str)]) -> Vec<(String, String)> {
    found
        .iter()
        .map(|&(file, anchor)| (file.to_owned(), anchor.to_owned()))
        .collect()
}

#[test]
fn links_give_the_file_and_the_anchor_of_each_link_to_a_guide() {
    assert_eq!(
        links(
            "[a](RB-x.md#step-1) [b](#local) [c](./g.md) [d](x.md#a b) [e](.md) [f](a.mdx) [g]() \
             [h](a.md#x\u{1f}y) [i](a.md/b.md#k) [j](a.md#k)"
        ),
        pairs(&[
            ("RB-x.md", "step-1"),
            ("", "local"),
            ("./g.md", ""),
            ("", ""),
            ("a.md/b.md", "k"),
            ("a.md", "k")
        ])
    );
    assert_eq!(
        links("]](b.md) ](c.md#) ](d.md#q))"),
        pairs(&[("b.md", ""), ("c.md", ""), ("d.md", "q")])
    );
    assert_eq!(links("no link"), pairs(&[]));
    assert_eq!(
        links("[x](RB-\u{fc}.md) [y](z.md#\u{fc})"),
        pairs(&[("z.md", "\u{fc}")])
    );
}

#[test]
fn table_lines_are_the_visible_lines_that_open_with_an_id_cell() {
    let text = "| `a-1` | x |\n| `-a` | x |\n| `A` | x |\n| `b`| x |\n```\n| `c` | x |\n```\n\
                <!--\n| `d` | x |\n-->\n| `e` | x |\n";
    let found: Vec<(String, &str)> = table_lines(text);
    assert_eq!(
        found,
        [
            ("a-1".to_owned(), "| `a-1` | x |"),
            ("e".to_owned(), "| `e` | x |")
        ]
    );
}
