use std::collections::{BTreeSet, HashMap};
use std::sync::LazyLock;

use super::{Block, anchors, blocked, enclosed, heading, line_ends, lines, marks, visible};
use crate::json::{Object, Value};
use crate::python;
use crate::readiness::documents_support::{self, admitted, spanned, text, text_of};
use crate::readiness::unspanned;

fn set(anchors: &[&str]) -> BTreeSet<String> {
    anchors.iter().map(|&anchor| anchor.to_owned()).collect()
}

fn holds(content: &str, expected: &[&str]) {
    assert_eq!(anchors(content), set(expected), "{content:?}");
}

#[test]
fn heading_anchors_follow_the_rendered_slugs() {
    holds(
        "## Steps\n## Steps\n## Title ##\n```\n# fenced\n```\n## [Link](http://x) text\n## C#\n",
        &["steps", "steps-1", "title", "link-text", "c"],
    );
    holds(
        "## [Restore](manual_(ops))\n## [Release](manual_(staging).md) now\n## [Open](x(y) end\n",
        &["restore", "release-now", "openxy-end"],
    );
    holds(
        "# Foo\n\n# Foo\n\n# Foo-1\n\n# Bar-1\n\n# Bar\n\n# Bar\n\n# Foo\n",
        &["foo", "foo-1", "foo-1-1", "bar-1", "bar", "bar-2", "foo-2"],
    );
    holds(
        concat!(
            "````\n<a id=\"in-fence\"></a>\n```\n# still fenced\n````\n",
            "`<a id=\"in-code\">` <!-- <a id=\"in-note\"> -->\n## Real {#custom}\n<a name=\"live\"></a>\n",
        ),
        &["real-custom", "live"],
    );
    let gap = " ".repeat(20000);
    holds(&format!("##{gap}Wide   gap{gap}#\n"), &["wide---gap"]);
    holds(
        concat!(
            "<!--\n# Hidden\n<a id=\"hidden\"></a>\n```\n-->\n# Shown\n  <!-- note -->\n# After\n",
            "text <!--\n# Still shown\n",
        ),
        &["shown", "after", "still-shown"],
    );
    holds(
        "```span``` text\n# Visible\n```\n# fenced\n```\n~~~ `info`\n# tilde fenced\n~~~\n# Last\n",
        &["visible", "last"],
    );
}

#[test]
fn an_anchor_after_a_comment_or_code_span_on_its_line_counts_nothing() {
    for (line, shown) in [
        (r#"<!----> <a id="v"> <!-- <a id="h"> -->"#, &[][..]),
        (r#"--> <!-- <a id="h"> --> <a id="v">"#, &[]),
        (r#"text <!--<a id="v">"#, &[]),
        (r#"text <!-- note --><a id="v">"#, &[]),
        ("# Use `code`", &["use-code"]),
        (r#"text `<a id="h">` <a id="v">"#, &[]),
        (r#"`` open ` <a id="v">"#, &[]),
        (r#"` <a id="v"> `` <a id="w">"#, &[]),
        (r#"`a` <a id="v"> `b`"#, &[]),
        ("text ` open\n`<a id=\"h\">` <a id=\"v\">", &[]),
        (r#"text <a id="v"> `"#, &[]),
        (r#"x <!--<a id="v">"#, &[]),
        (r#"<!-- <!---> <a id="v"> <!-- note -->"#, &[]),
        (r#"`` <a id="h"> ```a`` <a id="v">"#, &[]),
        ("# Matrix x", &["matrix-x"]),
    ] {
        holds(&format!("{line}\n"), shown);
    }
    assert!(anchors("## ##\n# Out\n").contains("out"));
}

#[test]
fn a_fence_or_comment_block_hides_its_opening_line_and_closes_only_on_its_own_mark() {
    for content in [
        "~~~\n# fenced\n```\n# still fenced\n~~~\n# Out\n",
        "```\n# fenced\n``` info\n# still fenced\n```\n# Out\n",
        "````\n# fenced\n ```\n# still fenced\n````\n# Out\n",
        "```\n# fenced\n ```\n# Out\n",
        "~~~ <a id=\"in-info\">\n# fenced\n~~~\n# Out\n",
        "<!-- <a id=\"in-opener\">\n# Hidden\n-->\n# Out\n",
        " ``` `code` text\n# Out\n",
    ] {
        holds(content, &["out"]);
    }
}

const RELEASE: &str = r#"<a id="release"></a>"#;

#[test]
fn an_explicit_anchor_counts_on_a_line_indented_under_four_columns_past_its_markers() {
    let quoted = "> ".repeat(40);
    for code in [
        format!("    {RELEASE}"),
        format!("\t{RELEASE}"),
        format!("  \t{RELEASE}"),
        format!("-     {RELEASE}"),
        format!(">     {RELEASE}"),
        format!("{quoted}    {RELEASE}"),
        format!("    printed\u{2028}{RELEASE}"),
    ] {
        holds(&format!("# Shown\n\n{code}\n"), &["shown"]);
    }
    for shown in [
        format!("   {RELEASE}"),
        format!("- {RELEASE} step"),
        format!("-    {RELEASE} step"),
        format!("1. {RELEASE} step"),
        format!("> {RELEASE} quoted"),
        format!(">    {RELEASE}"),
        format!("{quoted}{RELEASE}"),
    ] {
        holds(&format!("# Shown\n\n{shown}\n"), &["shown", "release"]);
    }
    holds(&format!("Text.\n    {RELEASE}\n"), &[]);
    holds(&format!("1. Step one.\n\n    {RELEASE}\n"), &[]);
    holds(&format!("# A\r\n{RELEASE}\r# B\n"), &["a", "release", "b"]);
}

#[test]
fn an_explicit_anchor_counts_only_where_its_whole_open_tag_leads_the_line() {
    for owned in [
        r#"<a href="`"></a> `<a id="y"></a>`"#,
        r#"<a title="<!--"></a> `--> <a id="y"></a>`"#,
        r#"<http://a/`b> `<a id="y"></a>`"#,
        r#"<img alt='<a id="y">'>"#,
        r#"[t](u "`") `<a id="y"></a>`"#,
        r#"[t](<a id="y">)"#,
        r#"[t](u '<a id="y">')"#,
        r#"![<a id="y"></a>](u)"#,
        r#"[foo]: <a id="y">"#,
        r#"see \` then `use <a id="y"></a> here`"#,
        r#"\<a id="y"></a>"#,
    ] {
        holds(&format!("# Shown\n\n{owned}\n"), &["shown"]);
    }
    for later in [
        r#"step <a id="y"></a>"#,
        r#"`c` <a id="y"></a>"#,
        r#"<!-- c --><a id="y"></a>"#,
        r#"\\<a id="y"></a>"#,
    ] {
        holds(&format!("# Shown\n\n{later}\n"), &["shown"]);
    }
    holds("<a id=\"y\"></a><a id=\"x\"></a>\n", &["y"]);
    assert!(!anchors("## <a id=\"y\"></a>Title\n").contains("y"));
    for leading in [
        r#"<a id="y"></a> step"#,
        r#"1. <a id="y"></a> Run `fleetctl drain`"#,
        "<a\tid=\"y\"></a>",
        "<a\x0cid=\"y\"></a>",
        "<a id=\"y\"\t>",
    ] {
        holds(&format!("# Shown\n\n{leading}\n"), &["shown", "y"]);
    }
    holds(
        "<a id=\"x`y`\"></a>\n<a id=\"id-\u{e9}\"></a>\n",
        &["x`y`", "id-\u{e9}"],
    );
}

#[test]
fn a_comment_closes_on_the_dashes_of_its_own_opener() {
    for whole in ["<!-->", "<!--->", "   <!--->"] {
        holds(&format!("{whole}\n{RELEASE}\n"), &["release"]);
    }
    for opened in ["<!--", "<!---", "<!-- note"] {
        holds(&format!("{opened}\n{RELEASE}\n-->\n# Shown\n"), &["shown"]);
    }
}

#[test]
fn a_fence_closes_on_a_run_at_the_start_of_a_line() {
    holds("- ```sh\n  cmd\n```\n<a id=\"fake\"></a>\n```\n", &[]);
    for inside in ["\t```", "```\u{a0}", "```\x0c", "    ```"] {
        holds(&format!("```\n{inside}\n{RELEASE}\n```\n"), &[]);
    }
    holds(&format!("```\nx\n``` \t\n{RELEASE}\n"), &["release"]);
    holds(&format!("\t```\n{RELEASE}\n"), &["release"]);
}

#[test]
fn the_scan_reads_each_line_alone_and_keeps_no_quote_list_or_paragraph_structure() {
    for unseen in [
        format!("> ```\n> {RELEASE}\n> ```\n"),
        format!("> <!--\n> {RELEASE}\n> -->\n"),
        format!("A <!-- note\n{RELEASE}\n-->\n"),
        format!("Run `the\n{RELEASE}\n` step\n"),
    ] {
        holds(&unseen, &["release"]);
    }
    holds(
        &format!("- ```\n  {RELEASE}\n  ```\n\n# Steps\n"),
        &["release"],
    );
    holds(
        &format!("- Release the hold:\n\t```sh\n  {RELEASE}\n  # release the hold\n\t```\n"),
        &["release", "release-the-hold"],
    );
    holds(
        &format!("- Step\n    ```\n  {RELEASE}\n    ```\n"),
        &["release"],
    );
    holds(
        &format!("- Step\n\n    ```sh\n    {RELEASE}\n    # comment\n    ```\n"),
        &[],
    );
    for closed in ["\t```\n", "    ```\n", "\nAfter the list.\n\n"] {
        holds(
            &format!("- Step\n  ```\n  cmd\n{closed}```\n{RELEASE}\n```\n"),
            &["release"],
        );
    }
    holds(
        "- Hold:\n  ```\n  fleetctl hold\n\t```\n```\n# drain the host\n```\n",
        &["drain-the-host"],
    );
    holds(
        &format!("- Step\n  ```\n  cmd\n  ```\n\n```\n{RELEASE}\n```\n<a id=\"real\"></a>\n"),
        &["real"],
    );
    holds(
        &format!("<details>\n```\n</details>\n\n```\n{RELEASE}\n```\n"),
        &["release"],
    );
    holds(
        "<pre>\n\n## Release the hold\n</pre>\n",
        &["release-the-hold"],
    );
    holds(
        "<details>\n<summary>Release</summary>\n## Release the hold\n</details>\n",
        &["release-the-hold"],
    );
    holds(
        "# Steps\n\n<a id=\"hold\"/>\n## Hold the device\n",
        &["steps", "hold", "hold-the-device"],
    );
    holds(
        "<details>\n<summary>Release</summary>\n\n## Release the hold\n</details>\n",
        &["release-the-hold"],
    );
    for led in ["# Steps\n", "", "Text\n"] {
        let found = anchors(&format!("{led}<a id=\"hold\"/>\n## Hold the device\n"));
        assert!(
            set(&["hold", "hold-the-device"]).is_subset(&found),
            "{led:?}"
        );
    }
    holds(&format!("<!--\ntext -->\n{RELEASE}\n"), &["release"]);
    for before in [
        "> ```\n> x\n> ```\n\n",
        "> ```\n> x\n\n",
        "- Step\n\n    ```\n    x\n    ```\n\n",
    ] {
        holds(&format!("{before}```\n{RELEASE}\n```\n"), &[]);
    }
    holds(
        "## <em>Restore</em>\n## _Restore_ now\n## A &amp; B\n",
        &["emrestoreem", "_restore_-now", "a-amp-b"],
    );
    holds(&format!("\\<!-- {RELEASE} -->\n"), &[]);
    holds("> # Quoted\n- # Listed\n", &[]);
}

#[test]
fn a_tag_counts_only_when_the_rest_of_it_is_a_whole_open_tag() {
    for broken in [
        r#"<a id="x""#,
        r#"<a id="x"--> text"#,
        r#"<a id="x" =1>"#,
        r#"<a id="x" <b>"#,
        r#"<a `c` id="x"></a>"#,
        r#"<a <!-- c --> id="x"></a>"#,
    ] {
        holds(&format!("# Shown\n\n{broken}\n"), &["shown"]);
    }
    for foreign in [
        "<a\u{a0}id=\"x\"></a>",
        "<a id=\"x\"\u{a0}>",
        "<a id=\"x\" d\u{e9}>",
        "<a\x0bid=\"x\"></a>",
    ] {
        holds(&format!("# Shown\n\n{foreign}\n"), &["shown"]);
    }
    holds("# Shown\n\n<a id=\"q&amp;x\"></a>\n", &["shown"]);
    for whole in [
        r##"<a id="x" href="#u">link</a>"##,
        r#"<a id="x"/>"#,
        r#"<a id="x" hidden></a>"#,
        r#"<a id="x" title='t' data-n=1 ></a>"#,
        r#"<a  id="x">"#,
    ] {
        holds(&format!("# Shown\n\n{whole}\n"), &["shown", "x"]);
    }
    holds(
        &format!("<a id=\"y\" {}>\n", "a=1 ".repeat(100_000)),
        &["y"],
    );
    holds(&format!("<a id=\"x\"{}\n", " a".repeat(300_000)), &[]);
    holds(
        &format!("{}    <a id=\"x\"></a>\n", "> ".repeat(100_000)),
        &[],
    );
}

#[test]
fn heading_anchors_scan_long_unclosed_delimiters_in_linear_time() {
    let line = format!(
        "text {}<a id=\"after-comments\">```{}\n",
        "<!--".repeat(100_000),
        " `` ".repeat(50_000)
    );
    let heading = format!("# {}{} Tail\n", "[".repeat(100_000), "[a](".repeat(50_000));
    let tail = format!("{}-tail", "a".repeat(50_000));
    holds(
        &format!("{line}{heading}<a name=\"end\"></a>\n"),
        &[&tail, "end"],
    );
}

const VALUES: &str = include_str!("scan_recorded.json");

static RECORDED: LazyLock<Object> =
    LazyLock::new(|| admitted(VALUES).unwrap_or_else(|why| panic!("{why}")));

fn number(number: usize) -> Value {
    Value::Integer(number.into())
}

fn marked(found: Vec<(usize, String, u8)>) -> Value {
    Value::Array(
        found
            .into_iter()
            .map(|(line, anchor, level)| {
                Value::Array(vec![number(line), text(&anchor), number(level.into())])
            })
            .collect(),
    )
}

fn shown(found: Vec<(usize, &str)>) -> Value {
    Value::Array(
        found
            .into_iter()
            .map(|(line, shown)| Value::Array(vec![number(line), text(shown)]))
            .collect(),
    )
}

fn used(used: &str, input: &str) -> Value {
    match used {
        "lines" => Value::Array(lines(input).into_iter().map(text).collect()),
        "line_ends" => spanned(input, line_ends(input)),
        "visible" => shown(visible(input)),
        "blocked" => Value::Array(
            blocked(input)
                .into_iter()
                .map(|(at, line, block)| {
                    let block = match block {
                        None => Value::Null,
                        Some(Block::Fence) => text("fence"),
                        Some(Block::Comment) => text("comment"),
                    };
                    Value::Array(vec![number(at), text(line), block])
                })
                .collect(),
        ),
        "marks" => marked(marks(input)),
        "heading" => heading(input).map_or(Value::Null, |(end, level)| {
            Value::Array(vec![text(&input[..end]), number(level.into())])
        }),
        "enclosed" => text(enclosed(input)),
        other => panic!("a row of the scan has no use {other}"),
    }
}

const DIFFERENCES: [(&str, &str, &str); 5] = [
    (
        "a sigma before a letter that is cased under Unicode 13.0.0 alone",
        "a\u{3c2}\u{295}",
        "a\u{3c3}\u{295}",
    ),
    (
        "a sigma before a mark assigned after Unicode 13.0.0",
        "a\u{3c3}b",
        "a\u{3c2}b",
    ),
    (
        "a sigma before a mark that is case-ignorable under Unicode 13.0.0 alone",
        "a\u{3c2}b",
        "a\u{3c3}b",
    ),
    (
        "a sigma before a sign that is case-ignorable under Unicode 13.0.0 alone",
        "a\u{3c2}b",
        "a\u{3c3}b",
    ),
    (
        "a sigma behind a letter that is cased under Unicode 13.0.0 alone",
        "\u{295}\u{3c3}",
        "\u{295}\u{3c2}",
    ),
];

#[test]
fn the_documents_are_the_29_ascii_runbook_files_at_the_recorded_commit() {
    LazyLock::force(&RECORDED);
    assert_eq!(documents_support::documents().count(), 29);
    assert!(documents_support::document(crate::readiness::README).starts_with('#'));
    for (path, document) in documents_support::documents() {
        assert!(
            path.starts_with(crate::readiness::RUNBOOKS) && path.ends_with(".md"),
            "{path}"
        );
        assert!(
            document.is_ascii(),
            "{path} holds a character outside ASCII"
        );
    }
    assert_eq!(
        documents_support::head("commit"),
        "7d0cc764d4393fd7e70696d5e23f4c13f0d0d487"
    );
    assert_eq!(
        documents_support::head("script"),
        "a9686c051b7a151b5ec3d2b864545f089ac57f5c"
    );
    assert_eq!(documents_support::head("python"), "3.9.25");
}

/// The SHA-256 of each recorded document's `unspanned` entries, joined by line feeds with an empty
/// text for an unread line. An entry carries the letter `x` in place of each code span, where the
/// recorded digest covers the entries with the span's two sides joined. These digests come from a run
/// of the script's later text over the recorded documents, with the older join on the lines of
/// `kept_lines`: five lines of three documents, each for a pipe inside a span. Each document keeps
/// its recorded unread lines.
const SPANNED: [(&str, &str); 29] = [
    (
        "docs/runbooks/failover/RB-activation.md",
        "0ea57e2143e6b3458bf0f8383afc34382cb05c31ea7e467dc4680a07775a01a6",
    ),
    (
        "docs/runbooks/failover/RB-attach-slots.md",
        "a0c4551ad16ceb4843dca6dcea57c31729f1f4fadd802dd95560fafea335f7b9",
    ),
    (
        "docs/runbooks/failover/RB-blocker.md",
        "61db3ae3615b474b74cbba5c1626b14ad85953170e17c406697c1e9e26c7a367",
    ),
    (
        "docs/runbooks/failover/RB-census.md",
        "2174ad3cfdfd91ee915dc815d761fa3f8eff45f243d7ffe0669ba60ecab43615",
    ),
    (
        "docs/runbooks/failover/RB-control-plane.md",
        "aee88fad16fc84f2d10cd09c34ad55e8cf89dbf86158815d11e1c87e1a1d9ab0",
    ),
    (
        "docs/runbooks/failover/RB-correlated-hold.md",
        "7a95ddbbf57a12219880ef5114b3300f2649caf1aa34d8a42c1c3bf1d490cf99",
    ),
    (
        "docs/runbooks/failover/RB-emergency-stop.md",
        "c865a448d923f0371ae934443207309cc36cf04ce757589769c6eb03988d6611",
    ),
    (
        "docs/runbooks/failover/RB-handoff.md",
        "c005640af29592b674e491a2238f026d8db85a09f9aae0f7a7c3a5e723b1e59a",
    ),
    (
        "docs/runbooks/failover/RB-hold-device.md",
        "1f93ddb5d02f6a065807a28dc4df28aca5c6e9abbd1664c7ab0e03127d527224",
    ),
    (
        "docs/runbooks/failover/RB-host-replacement.md",
        "e861ba0e84963638b8311d1a41c3e58392a8f10cb1f8b4ff4b32decb812e87aa",
    ),
    (
        "docs/runbooks/failover/RB-orphan-cleanup.md",
        "81ffc9318a82663730067eca2a7c6c4db97054d51d4f1a423ba2964d5baa8774",
    ),
    (
        "docs/runbooks/failover/RB-retirement.md",
        "41273abc36d9e86786bce6363453966d690aaa8345bfe33f663766545f887075",
    ),
    (
        "docs/runbooks/failover/RB-rollback.md",
        "63c4c722454bc9de30351f02cc94d533cf4050699dd1286aa397b21a7c1e04c0",
    ),
    (
        "docs/runbooks/failover/RB-route-control-plane.md",
        "8256c7f07e41a74980a04074e7a9d368bb5860d8f7960c071ce0e671fc1dd2ad",
    ),
    (
        "docs/runbooks/failover/RB-route-deploy.md",
        "4b1254650af2499a762cfc872cf862280f04808f967d947e7b2d5e05bc1e00ff",
    ),
    (
        "docs/runbooks/failover/RB-route-device.md",
        "7bdc50c567400bc9c7365e37973f081ea49657c3356d68359ea6a319397db819",
    ),
    (
        "docs/runbooks/failover/RB-route-network.md",
        "bc06740f9cf6ba6cbcbe5f2318321d94e8c1ac773cb690c6c4527551ad504c6d",
    ),
    (
        "docs/runbooks/failover/RB-route-ownership.md",
        "3e8223a81d9b94919a92c780fcbcccf373ecaf20774c6934c077ea880cdbafc6",
    ),
    (
        "docs/runbooks/failover/RB-route-recovery.md",
        "5a3a6ef95a8de6b54aed08c1f3e3c3fd39cdd46b105801610257b1fffc6df785",
    ),
    (
        "docs/runbooks/failover/RB-route-standby-capacity.md",
        "de07bdc6620ec9f26d7d546361a5527fbfebceed03e531de00ebc20be9b321d2",
    ),
    (
        "docs/runbooks/failover/RB-route-store.md",
        "9edfdf5c7f3018a5b9011fe441264379de67a14c813d5d2b3bf4cd4cf31b4e1f",
    ),
    (
        "docs/runbooks/failover/RB-route-telemetry.md",
        "66d033062de121d2066d0e3f53a3e82bb7a8c02a839bace3b297752429212d73",
    ),
    (
        "docs/runbooks/failover/RB-store-degraded.md",
        "9e62d193987ae08bcc69ccb10404f1d83c7515e628d17059ca36a334fa815cea",
    ),
    (
        "docs/runbooks/failover/RB-unknown-write.md",
        "ff1383800b502324ddc10bd14897d42b6cfb960d660912e57aa297a1d61477ed",
    ),
    (
        "docs/runbooks/failover/RB-volume-unnamed.md",
        "fd38353ef59daec170664a50bfee3c501305a6c13336645b0cd9a8946c5c6fec",
    ),
    (
        "docs/runbooks/failover/RB-wave.md",
        "75d2ad87aba24dedb01ed5ec64be09cebfa7f79d13b3f2120c18d52e9f5dc1be",
    ),
    (
        "docs/runbooks/failover/RB-zone-hold.md",
        "3f2a105d89029936b834a72be5517b65b2a0a10808cd33e952e593ab1755fa3c",
    ),
    (
        "docs/runbooks/failover/RB-zone-return.md",
        "79cdfa711924b11058751fe6f23686a2bcf3b6aa8a9cf601eb98694d4e15a11e",
    ),
    (
        "docs/runbooks/failover/README.md",
        "6a0af2eb7bd71c89d655fc932d54ed94f0df2b61aac7bfc8e54d096c20312fa2",
    ),
];

#[test]
fn each_document_gives_the_recorded_marks_and_visible_lines() {
    let Some(Value::Array(recorded)) = RECORDED.get("documents") else {
        panic!("the values file holds an array documents");
    };
    let mut held = 0;
    for (path, document) in documents_support::documents() {
        let Some(Value::Object(entry)) = recorded
            .iter()
            .find(|entry| matches!(entry, Value::Object(entry) if text_of(entry.get("path")) == Some(path)))
        else {
            panic!("the values file records {path}");
        };
        assert_eq!(Some(&marked(marks(document))), entry.get("marks"), "{path}");
        let shown = visible(document);
        let numbered: String = shown
            .iter()
            .map(|(at, line)| format!("{at}\t{line}\n"))
            .collect();
        let Some(Value::Object(counted)) = entry.get("visible") else {
            panic!("{path} records its visible lines");
        };
        assert_eq!(Some(&number(shown.len())), counted.get("count"), "{path}");
        assert_eq!(
            text_of(counted.get("sha256")),
            Some(python::hexdigest(numbered.as_bytes()).as_str()),
            "{path}"
        );
        let rest = unspanned(shown.iter().copied());
        let unread: Vec<Value> = shown
            .iter()
            .filter(|(line, _)| matches!(rest.get(line), Some(None)))
            .map(|&(line, _)| number(line))
            .collect();
        let entries = shown
            .iter()
            .map(|(line, _)| match rest.get(line) {
                Some(Some(entry)) => entry.as_ref(),
                Some(None) => "",
                None => panic!("{path}: line {line} has an entry"),
            })
            .collect::<Vec<_>>()
            .join("\n");
        let Some(Value::Object(read)) = entry.get("unspanned") else {
            panic!("{path} records its unspanned entries");
        };
        assert_eq!(Some(&Value::Array(unread)), read.get("none"), "{path}");
        let Some(&(_, stated)) = SPANNED.iter().find(|(document, _)| *document == path) else {
            panic!("{path} has its digest of the entries");
        };
        assert_eq!(python::hexdigest(entries.as_bytes()), stated, "{path}");
        assert_ne!(text_of(read.get("sha256")), Some(stated), "{path}");
        held += 1;
    }
    assert_eq!(held, recorded.len());
}

#[test]
fn a_values_file_that_names_another_recording_is_refused() {
    assert!(admitted(VALUES).is_ok());
    let digest = python::hexdigest(include_bytes!("documents_recorded.json"));
    let named = format!("\"{}\"", documents_support::DOCUMENTS_FILE);
    for (key, recorded, other) in [
        ("documents", named.as_str(), "\"other.json\""),
        ("documents_sha256", digest.as_str(), "0000"),
        (
            "commit",
            documents_support::head("commit"),
            "0000000000000000000000000000000000000000",
        ),
        ("script", documents_support::head("script"), "0000"),
    ] {
        assert!(VALUES.contains(recorded), "{key}");
        let changed = VALUES.replacen(recorded, other, 1);
        let why = admitted(&changed).err().unwrap_or_default();
        assert!(why.contains(&format!("another {key}")), "{key}: {why}");
    }
}

#[test]
fn each_row_gives_the_script_s_recorded_result_but_the_stated_differences() {
    let rows = documents_support::rows(&RECORDED);
    assert!(rows.len() > 80, "{} rows", rows.len());
    for row in &rows {
        let found = used(row.used, row.input);
        if let Some(&(_, ours, theirs)) = DIFFERENCES.iter().find(|(name, ..)| *name == row.name) {
            assert_eq!(found, marked(vec![(0, ours.to_owned(), 1)]), "{}", row.name);
            assert_eq!(
                row.result,
                &marked(vec![(0, theirs.to_owned(), 1)]),
                "{}",
                row.name
            );
        } else {
            assert_eq!(&found, row.result, "{}: {:?}", row.name, row.input);
        }
    }
}

#[test]
fn each_paired_row_differs_from_its_pair_in_one_character() {
    let rows = documents_support::rows(&RECORDED);
    assert_eq!(documents_support::pairs_hold(&rows), 71);
}

#[test]
fn each_stated_difference_has_its_row() {
    let rows = documents_support::rows(&RECORDED);
    for (name, ..) in DIFFERENCES {
        assert!(rows.iter().any(|row| row.name == name), "{name}");
    }
}

fn code_point(value: &Value) -> Result<u32, String> {
    let Value::Integer(code) = value else {
        return Err(format!("a code point is an integer, not {value:?}"));
    };
    code.to_string()
        .parse()
        .ok()
        .filter(|&code| code <= 0x10_ffff)
        .ok_or_else(|| format!("{code} is a code point"))
}

fn ranges(recorded: &[Value], scalars: bool) -> Result<Vec<(u32, u32)>, String> {
    let mut found: Vec<(u32, u32)> = Vec::with_capacity(recorded.len());
    for (at, range) in recorded.iter().enumerate() {
        let Value::Array(range) = range else {
            return Err(format!("the range at {at} is a pair, not {range:?}"));
        };
        let [low, high] = range.as_slice() else {
            return Err(format!(
                "the range at {at} holds two code points: {range:?}"
            ));
        };
        let (low, high) = (code_point(low)?, code_point(high)?);
        if low > high || found.last().is_some_and(|&(_, last)| low <= last) {
            return Err(format!("the range at {at} stands in order: {low}..={high}"));
        }
        if scalars && low <= 0xdfff && high >= 0xd800 {
            return Err(format!(
                "the range at {at} holds no surrogate: {low}..={high}"
            ));
        }
        found.push((low, high));
    }
    Ok(found)
}

fn within(ranges: &[(u32, u32)], code: u32) -> bool {
    let at = ranges.partition_point(|&(_, high)| high < code);
    ranges.get(at).is_some_and(|&(low, _)| low <= code)
}

fn lowercasing(member: &str) -> &'static [Value] {
    let Some(Value::Object(table)) = RECORDED.get("lowercase") else {
        panic!("the values file records the interpreter's lowercasing");
    };
    assert_eq!(text_of(table.get("unicode")), Some("13.0.0"));
    match table.get(member) {
        Some(Value::Array(items)) => items,
        other => panic!("the lowercasing records an array {member}, not {other:?}"),
    }
}

fn lowered(entries: &[Value]) -> Result<HashMap<u32, &str>, String> {
    let mut lowered = HashMap::with_capacity(entries.len());
    for entry in entries {
        let Value::Array(pair) = entry else {
            return Err(format!("a changed code point is a pair, not {entry:?}"));
        };
        let [code, low] = pair.as_slice() else {
            return Err(format!("{entry:?} holds a code point and a text"));
        };
        let code = code_point(code)?;
        if char::from_u32(code).is_none() {
            return Err(format!("{code} is a Unicode scalar value"));
        }
        let low = text_of(Some(low)).ok_or_else(|| format!("{entry:?} holds a text"))?;
        if lowered.insert(code, low).is_some() {
            return Err(format!("{code} is recorded once"));
        }
    }
    Ok(lowered)
}

#[test]
fn the_recorded_tables_refuse_a_malformed_or_repeated_entry() {
    let pair = |code: usize, low: &str| Value::Array(vec![number(code), text(low)]);
    assert!(lowered(&[pair(0x41, "a"), pair(0x130, "i\u{307}")]).is_ok());
    for entries in [
        vec![pair(0x41, "a"), pair(0x41, "a")],
        vec![pair(0xd800, "a")],
        vec![pair(0x11_0000, "a")],
        vec![Value::Array(vec![number(0x41), text("a"), text("b")])],
        vec![Value::Array(vec![number(0x41)])],
    ] {
        assert!(lowered(&entries).is_err(), "{entries:?}");
    }
    let range = |low: usize, high: usize| Value::Array(vec![number(low), number(high)]);
    assert!(ranges(&[range(0, 0), range(1, 5), range(0xd800, 0x10_ffff)], false).is_ok());
    assert!(ranges(&[range(0, 0), range(1, 5), range(0xe000, 0x10_ffff)], true).is_ok());
    for surrogates in [
        range(0xd800, 0xdfff),
        range(0xd7ff, 0xe000),
        range(0xdfff, 0xdfff),
    ] {
        assert!(ranges(std::slice::from_ref(&surrogates), false).is_ok());
        assert!(ranges(&[surrogates], true).is_err());
    }
    for recorded in [
        vec![range(5, 1)],
        vec![range(4, 6), range(1, 2)],
        vec![range(1, 5), range(5, 6)],
        vec![range(1, 0x11_0000)],
        vec![Value::Array(vec![number(1)])],
    ] {
        assert!(ranges(&recorded, false).is_err(), "{recorded:?}");
    }
}

#[test]
fn the_lowercasing_differs_from_the_interpreter_s_at_95_code_points_unicode_13_leaves_unassigned() {
    let lowered = lowered(lowercasing("changed")).unwrap_or_else(|why| panic!("{why}"));
    let assigned = ranges(lowercasing("assigned"), false).unwrap_or_else(|why| panic!("{why}"));
    let mut differing = Vec::new();
    for character in (0..=0x10_ffff).filter_map(char::from_u32) {
        let code = u32::from(character);
        let ours: String = character.to_lowercase().collect();
        let theirs = lowered
            .get(&code)
            .map_or_else(|| character.to_string(), |&low| low.to_owned());
        if ours != theirs {
            assert!(
                !within(&assigned, code),
                "U+{code:04X} lowercases to {ours:?}, not {theirs:?}"
            );
            differing.push(code);
        }
    }
    assert_eq!(char::UNICODE_VERSION, (17, 0, 0));
    assert_eq!(differing.len(), 95);
    assert!(differing.contains(&0xa7c0));
}

#[test]
fn a_sigma_takes_another_form_than_the_interpreter_s_beside_610_code_points() {
    let (medial, assigned) = (
        ranges(lowercasing("medial"), true).unwrap_or_else(|why| panic!("{why}")),
        ranges(lowercasing("assigned"), false).unwrap_or_else(|why| panic!("{why}")),
    );
    let mut differing = Vec::new();
    for character in (0..=0x10_ffff).filter_map(char::from_u32) {
        let lowered = format!("a\u{3a3}{character}b").to_lowercase();
        let ours = lowered.chars().nth(1) == Some('\u{3c3}');
        if ours != within(&medial, u32::from(character)) {
            differing.push(u32::from(character));
        }
    }
    assert_eq!(char::UNICODE_VERSION, (17, 0, 0));
    assert_eq!(differing.len(), 610);
    let assigned: Vec<u32> = differing
        .into_iter()
        .filter(|&code| within(&assigned, code))
        .collect();
    assert_eq!(assigned, [0x295, 0x1734, 0x1171e]);
}
