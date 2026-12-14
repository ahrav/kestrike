//! Both `code()` and `masked()` preserve source byte offsets and line feed positions. `rust_views`
//! reports an unterminated block comment at its opening line.

use super::views::rust_views;
use crate::text::Text;

const SOURCE: &str = "// é opens\nfn a() { let s = \"x // y\"; }\n/* b\n /* c */ ü */ fn b() { r#\"q\"z\"#; 'c'; b\"w\"; }\n";

#[test]
fn a_view_keeps_each_offset_and_line_of_its_source() {
    let views = rust_views(SOURCE, &Text::from("a.rs"), false).unwrap();
    for view in [views.code(), views.masked()] {
        assert_eq!(view.len(), SOURCE.len());
        let feeds = |text: &str| {
            text.match_indices('\n')
                .map(|(at, _)| at)
                .collect::<Vec<_>>()
        };
        assert_eq!(feeds(view), feeds(SOURCE));
    }
    let at = |needle: &str| SOURCE.find(needle).unwrap();
    assert_eq!(
        views.code(),
        format!(
            "{}\nfn a() {{ let s = \"x // y\"; }}\n{}\n{} fn b() {{ r#\"q\"z\"#; 'c'; b\"w\"; }}\n",
            " ".repeat("// é opens".len()),
            " ".repeat("/* b".len()),
            " ".repeat(" /* c */ ü */".len()),
        )
    );
    let masked = views.masked();
    assert_eq!(
        &masked[at("\"x")..at("; }\n/*")],
        format!("\"{}", " ".repeat(7))
    );
    assert_eq!(
        &masked[at("r#\"")..at("; 'c'")],
        format!("r{}", " ".repeat(7))
    );
    assert_eq!(&masked[at("'c'")..at("; b\"w")], "'  ");
    assert_eq!(&masked[at("b\"w")..], "b\"  ; }\n");
    assert_eq!(
        views.strings().collect::<Vec<_>>(),
        [
            (at("\"x"), "x // y"),
            (at("r#\""), "q\"z"),
            (at("\"w\""), "w")
        ]
    );
    assert_eq!(views.string(at("r#\"")), Some("q\"z"));
    assert_eq!(views.string(at("'c'")), None);
}

#[test]
fn an_open_block_comment_is_refused_by_its_line_and_cut_reads_it_to_the_end() {
    let text = "fn a() {}\n\n/* open /* nested */\nfn b() {}\n";
    let refused = rust_views(text, &Text::from("open.rs"), false).unwrap_err();
    assert_eq!(
        refused.sentence(),
        &"open.rs:3 opens a block comment that never closes"
    );
    let views = rust_views(text, &Text::from("open.rs"), true).unwrap();
    let opened = text.find("/*").unwrap();
    let blanked = format!("{}\n{}\n", " ".repeat(20), " ".repeat(9));
    assert_eq!(views.code(), format!("{}{blanked}", &text[..opened]));
    assert_eq!(views.masked(), views.code());
    let closed = rust_views(&text[..opened], &Text::from("closed.rs"), false).unwrap();
    assert_eq!(closed.code(), &text[..opened]);
}
