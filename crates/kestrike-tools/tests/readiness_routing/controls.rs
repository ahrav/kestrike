use super::scans::{cells_of, linked_path};

#[test]
fn cells_of_cuts_at_each_pipe_that_no_backslash_stands_before() {
    let recorded: [(&str, &[&str]); 11] = [
        (
            "| `a` | page | a \\| b | y | z |",
            &["`a`", "page", "a \\| b", "y", "z"],
        ),
        (
            "| `a` | page | a \\\\| b | y | z |",
            &["`a`", "page", "a \\\\| b", "y", "z"],
        ),
        (
            "| `a` | page | a \\\\\\| b | y | z |",
            &["`a`", "page", "a \\\\\\| b", "y", "z"],
        ),
        ("| `a` | `x | y` | z |", &["`a`", "`x", "y`", "z"]),
        ("||  `a` | b ||", &["`a`", "b"]),
        ("  | a | b |  ", &["a", "b"]),
        ("\\| a |", &["\\| a"]),
        ("|a|\u{a0}|b|", &["a", "", "b"]),
        ("| a | b \\|", &["a", "b \\"]),
        ("|", &[""]),
        ("", &[""]),
    ];
    for (line, cells) in recorded {
        assert_eq!(cells_of(line), cells, "{line:?}");
    }
}

#[test]
fn linked_path_resolves_a_name_from_the_directory_of_its_holder() {
    let guide = "docs/runbooks/failover/RB-route-store.md";
    let recorded = [
        (guide, "RB-x.md", "docs/runbooks/failover/RB-x.md"),
        (guide, "./RB-x.md", "docs/runbooks/failover/RB-x.md"),
        (guide, "../RB-x.md", "docs/runbooks/RB-x.md"),
        (
            guide,
            "../failover/RB-x.md",
            "docs/runbooks/failover/RB-x.md",
        ),
        (guide, "../../agents/guide.md", "docs/agents/guide.md"),
        (guide, "a//b.md", "docs/runbooks/failover/a/b.md"),
        (guide, "../../../notes.md", "notes.md"),
        (guide, "../../../../notes.md", "../notes.md"),
        (guide, "/tmp/notes.md", "/tmp/notes.md"),
        (guide, "//x.md", "//x.md"),
        (guide, "///x.md", "/x.md"),
        (guide, "routes/../RB-x.md", "docs/runbooks/failover/RB-x.md"),
        (guide, ".", "docs/runbooks/failover"),
        (guide, "", "docs/runbooks/failover"),
        ("RB.md", "../x.md", "../x.md"),
        ("RB.md", "x.md", "x.md"),
        ("/abs/RB.md", "../../../x.md", "/x.md"),
        ("a//b/RB.md", "./x.md", "a/b/x.md"),
        (
            "docs/runbooks/failover/routes/RB-route-store.md",
            "../RB-x.md",
            "docs/runbooks/failover/RB-x.md",
        ),
    ];
    for (holder, name, path) in recorded {
        assert_eq!(linked_path(name, holder), path, "{holder:?} {name:?}");
    }
}
