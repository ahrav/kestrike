//! Holds the reading of a definition to TLA+: two layouts of the same tokens read alike exactly where TLA+
//! parses them alike. The tables state how SANY parses each layout.

use super::super::definitions;
use super::laid_out;

/// The layouts of one row parse alike.
const ALIKE: &[&[&str]] = &[
    // A list moves as a whole.
    &[
        r"A == /\ a
     /\ b",
        r"A ==
  /\  a
  /\  b",
    ],
    // `/\` and `∧` are one operator to a list, and each keeps its own spelling here.
    &[
        r"A == ∧ a
     /\ b",
        r"A ==
∧ a
/\ b",
    ],
    // A word, a comma or a bracket that no item holds ends a list at any column.
    &[
        r"A == IF /\ a
        /\ b THEN \/ c
                  \/ d ELSE e",
        r"A == IF /\ a
        /\ b
     THEN \/ c
          \/ d
     ELSE e",
    ],
    &[
        r"A == [x |-> f(/\ a
              /\ b, c), y |-> /\ d
                              /\ e] = g",
        r"A == [x |-> f(/\ a
              /\ b
        , c), y |-> /\ d
                    /\ e
     ] = g",
    ],
    &[
        r"A == CASE /\ a
          /\ b -> \/ c
                  \/ d [] e -> f [] OTHER -> g",
        r"A == CASE /\ a
          /\ b
       -> \/ c
          \/ d
       [] e -> f
       [] OTHER -> g",
    ],
    &[
        r"A == LET p == /\ a
              /\ b q == c IN p",
        r"A == LET p == /\ a
              /\ b
         q == c
     IN p",
    ],
    // The comma of the quantifier ends no list around it.
    &[
        r"A == /\ \E x \in S, y \in T : a
     /\ b",
        r"A == /\ \E x \in S,
          y \in T : a
     /\ b",
    ],
    // A tab runs to the next multiple of eight.
    &["A ==\n        /\\ a\n\t/\\ b", "A ==\n  /\\ a\n  /\\ b"],
    &[
        "A ==\n           /\\ a\n(*\t*) /\\ b",
        "A ==\n  /\\ a\n  /\\ b",
    ],
    // Blanks part tokens that the longest match parts.
    &[
        r"A == S\T = <<1>> /\ [B]_v /\ WF_v(c'=1)",
        r"A == S \ T = << 1 >> /\ [ B ]_ v /\ WF_ v ( c ' = 1 )",
    ],
    &[r"A == 1..n = {-1} \o s", r"A == 1 .. n={ - 1 }\o s"],
    // A `[]` is a box where an expression begins, and it parts two arms of a `CASE` where one has ended.
    &[
        r"A == CASE a -> []b [] c -> d",
        r"A == CASE a -> [] b
       []c -> d",
    ],
];

/// The layouts of one row hold the same signs in the same order and parse apart.
const APART: &[&[&str]] = &[
    // The second conjunct is an item of the list, an operator inside its first item and an operator behind it.
    &[
        r"A == /\ a
     /\ c",
        r"A == /\ a
      /\ c",
        r"A == /\ a
    /\ c",
    ],
    &[
        r"A == /\ \/ a
        \/ b
     /\ c",
        r"A == /\ \/ a
        \/ b
        /\ c",
        r"A == /\ \/ a
        \/ b
         /\ c",
    ],
    // `=> b` belongs to the last item or to the whole list.
    &[
        r"A == /\ a
     /\ b
      => c",
        r"A == /\ a
     /\ b
   => c",
    ],
    // `\land` opens no list and is no item of one.
    &[
        r"A == /\ a
     \land b",
        r"A == /\ a
      \land b",
    ],
    // The list of the last arm takes its own operators alone.
    &[
        r"A == \/ CASE a -> \/ b
     \/ c",
        r"A == \/ CASE a -> \/ b
                  \/ c",
    ],
    // A blank inside an operator makes two of it, and one inside a string is a part of the string.
    &[r"A == a -- b", r"A == a - - b"],
    &["A == \"a b\"", "A == \"a  b\""],
];

#[test]
fn layouts_that_parse_alike_read_alike() {
    for layouts in ALIKE {
        let (first, _) = laid_out(layouts[0]);
        for layout in &layouts[1..] {
            assert_eq!(laid_out(layout).0, first, "{layout}");
        }
    }
}

#[test]
fn layouts_that_parse_apart_read_apart() {
    for layouts in APART {
        for (at, layout) in layouts.iter().enumerate() {
            for other in &layouts[..at] {
                assert_ne!(laid_out(layout).0, laid_out(other).0, "{layout}\n{other}");
            }
        }
    }
}

/// A field is a name of its record and no reference: `n` behind the dot, `k` of the record and `t` of the
/// set of records. The names of a string and of a comment are none either.
#[test]
fn a_definition_reads_as_its_tokens_its_lists_and_the_names_it_refers_to() {
    let source = "A(i) == \\* drops B\n    /\\ r.n' = [k |-> i, m |-> \"B  C\"]\n    /\\ [D]_vars \\in [t : S]\n";
    let (text, names) = laid_out(source);
    assert_eq!(
        text,
        "A ( i ) ==⟦ /\\ r . n ' = [ k |-> i , m |-> \"B  C\" ]⟧⟦ /\\ [ D ]_ vars \\in [ t : S ]⟧"
    );
    assert_eq!(names, ["A", "i", "r", "i", "D", "vars", "S"]);
}

/// `Top` uses `Down`, which a `RECURSIVE` line declares above it, and binds `later`, which the module defines
/// below. A walk that takes no definition below a use loses `Down`, and one that takes each name keeps
/// `later`.
#[test]
fn a_reading_holds_what_the_definition_reaches_above_it_and_by_recursion() {
    let module = "---- MODULE M ----\nCONSTANT Cap\nRECURSIVE Down(_)\nAlone == 1\nBase == Cap\n\
                  Top == \\E later \\in {Base} : Down(later)\n\
                  Down(n) == IF n = 0 THEN Top ELSE Down(n - 1)\nlater == 2\n====";
    let found = definitions(module).unwrap();
    let down = "Down ( n ) == IF n = 0 THEN Top ELSE Down ( n - 1 )";
    let top = "Top == \\E later \\in { Base } : Down ( later )";
    let both = format!("Base == Cap\n{down}\n{top}");
    assert_eq!(found.reading("Top"), Some(both.clone()));
    assert_eq!(found.reading("Down"), Some(both));
    assert_eq!(found.reading("later").as_deref(), Some("later == 2"));
    assert_eq!(found.reading("Cap"), None);
}
