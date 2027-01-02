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

/// `Op` and `Two` are operators and `Cap` a constant of the module `Other`, whose instance `I` is. No other
/// module's name is a name of this one.
#[test]
fn a_name_that_belongs_to_an_instance_is_no_name_of_the_module() {
    let (_, names) = laid_out("A(i) == I!Op + I!Two(Arg)!1");
    assert_eq!(names, ["A", "i", "I", "I", "Arg"]);
    let (_, names) = laid_out("I == INSTANCE Other WITH Cap <- Arg, v ← w");
    assert_eq!(names, ["I", "INSTANCE", "WITH", "Arg", "w"]);
}

/// A unit ends the text of the definition above it at each column, also a unit that the reader refuses at
/// column 0, and an indented `RECURSIVE` line declares its operators as one at column 0 does. The
/// `RECURSIVE` inside a `LET`, the `INSTANCE` that is a definition's body and a field that is named like a
/// unit's head begin no unit: a reader that ends the text there passes a change behind it.
#[test]
fn a_definition_ends_at_the_next_unit_at_each_column() {
    let module = |unit: &str| {
        let text = format!(
            "---- MODULE M ----\nBase == /\\ 1\n{unit}\nTop == \\/ Down(Base)\nDown(n) == n\n===="
        );
        definitions(&text)
    };
    let known = [
        "ASSUME TRUE",
        "CONSTANT N",
        "CONSTANTS M, N",
        "VARIABLE v",
        "VARIABLES v, w",
        "----",
        "RECURSIVE Down(_)",
    ];
    let others = [
        "ASSUMPTION TRUE",
        "AXIOM TRUE",
        "THEOREM TRUE",
        "LEMMA TRUE",
        "PROPOSITION TRUE",
        "COROLLARY TRUE",
        "INSTANCE Other",
        "LOCAL INSTANCE Other",
        "USE DEF Base",
        "HIDE DEF Base",
    ];
    let indented = ["  ", "\t", "(* c *) "].into_iter().flat_map(|blank| {
        known
            .iter()
            .chain(&others)
            .map(move |unit| format!("{blank}{unit}"))
    });
    for unit in known.map(str::to_owned).into_iter().chain(indented) {
        let found = module(&unit).unwrap();
        let base = "Base ==⟦ /\\ 1⟧";
        assert_eq!(found.reading("Base").as_deref(), Some(base), "{unit}");
        let down = if unit.contains("RECURSIVE") {
            "\nDown ( n ) == n"
        } else {
            ""
        };
        let top = format!("{base}{down}\nTop ==⟦ \\/ Down ( Base )⟧");
        assert_eq!(found.reading("Top"), Some(top), "{unit}");
    }
    for body in [
        "LET RECURSIVE f ( _ ) f ( n ) == n IN f ( 1 )",
        "INSTANCE Other",
        "\"ASSUME TRUE\"",
        "[ ASSUME |-> 1 , LOCAL |-> r . CONSTANT ] . USE",
    ] {
        let found = module(&format!("Whole ==\n  {body}")).unwrap();
        assert_eq!(found.reading("Whole"), Some(format!("Whole == {body}")));
    }
}

/// `Top` uses `Down`, which a `RECURSIVE` line declares above it, and binds `later`, which the module defines
/// below. A walk that takes no definition below a use loses `Down`, and one that takes each name keeps
/// `later`. `Early` binds `Down` ahead of that line, and a walk that takes the line for the whole module
/// takes the operator for the parameter.
#[test]
fn a_reading_holds_what_the_definition_reaches_above_it_and_by_recursion() {
    let module = "---- MODULE M ----\nCONSTANT Cap\nEarly(Down) == Down\nRECURSIVE Down(_)\nAlone == 1\n\
                  Base == Cap\n\
                  Top == \\E later \\in {Base} : Down(later)\n\
                  Down(n) == IF n = 0 THEN Top ELSE Down(n - 1)\nlater == 2\n====";
    let found = definitions(module).unwrap();
    let down = "Down ( n ) == IF n = 0 THEN Top ELSE Down ( n - 1 )";
    let top = "Top == \\E later \\in { Base } : Down ( later )";
    let both = format!("Base == Cap\n{down}\n{top}");
    assert_eq!(found.reading("Top"), Some(both.clone()));
    assert_eq!(found.reading("Down"), Some(both));
    assert_eq!(
        found.reading("Early").as_deref(),
        Some("Early ( Down ) == Down")
    );
    assert_eq!(found.reading("later").as_deref(), Some("later == 2"));
    assert_eq!(found.reading("Cap"), None);
}
