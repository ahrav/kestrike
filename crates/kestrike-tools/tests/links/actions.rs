//! The cases of the digest that a row records of its action's definition: which changes of the model the
//! check refuses, which it passes, and what the row must hold. Each digest here is that of a text written
//! out by hand.

use kestrike_tools::json::Object;

use super::anchors::sha256;
use super::support::{MODEL, Tree, anchors, lines, object, string};

/// The refusal of the row of `name`, whose anchor `number` records another digest than that of `reading`.
fn changed(name: &str, number: usize, reading: &str) -> String {
    format!(
        "{MODEL} action {name} anchor {number}: the definition of {name} or one that it reaches in {MODEL} \
         changed; read its old text beside the new one and the row, then record its current digest {}",
        sha256(reading)
    )
}

/// The refusal of the row of `name` that records no digest of its action, whose text is `reading`.
pub(super) fn unrecorded(name: &str, reading: &str) -> String {
    format!(
        "{MODEL} action {name}: no anchor on {MODEL} records the digest of the action's definition; read the \
         definition, each one that it reaches there and the row, then record its current digest {}",
        sha256(reading)
    )
}

/// Changes the anchor of the row of `name` on the model, the last one of the row.
fn own(tree: &Tree, name: &str, change: impl FnOnce(&mut Object)) {
    tree.change_row(name, |rows, at| {
        let own = anchors(object(&mut rows[at])).last_mut();
        change(object(own.expect("an anchor on the model")));
    });
}

#[test]
fn an_action_emptied_under_its_name_is_refused() {
    let tree = Tree::new("action-emptied");
    tree.edit(
        MODEL,
        "CBegin == c' = 1 /\\ UNCHANGED <<stop, o>>",
        "CBegin == TRUE",
    );
    assert_eq!(
        tree.check(),
        lines(&[&changed("CBegin", 1, "CBegin == TRUE")])
    );
}

/// `Done` names `Finished`, and `Finished` names `Stopped`. A digest of the action's own text, or of that
/// and the definitions it names itself, stays as it was.
#[test]
fn a_definition_that_an_action_reaches_through_another_emptied_under_its_name_is_refused() {
    let tree = Tree::new("action-helper");
    tree.edit(MODEL, "Stopped == stop\n", "Stopped == TRUE\n");
    let reading = "Done == ( Finished \\/ Held ) /\\ UNCHANGED vars\n\
                   Finished == Stopped\n\
                   Held == c > 0\n\
                   Stopped == TRUE\n\
                   vars == << stop , c , o >>";
    assert_eq!(tree.check(), lines(&[&changed("Done", 0, reading)]));
}

/// The conjunct moves into the second disjunct by its blanks alone. A digest that collapses each run of
/// blanks stays as it was.
#[test]
fn a_conjunct_moved_to_another_depth_is_refused() {
    let tree = Tree::new("action-depth");
    tree.edit(MODEL, "\n    /\\ c' = 0\n", "\n          /\\ c' = 0\n");
    let reading =
        "CClose ==⟦ /\\⟦ \\/ c = 1⟧⟦ \\/ c = 2 /\\ c ' = 0⟧⟧⟦ /\\ UNCHANGED << stop , o >>⟧";
    assert_eq!(tree.check(), lines(&[&changed("CClose", 0, reading)]));
}

/// The control moves the list of conjuncts and the list of disjuncts inside it to other columns, joins and
/// parts tokens that stay the same tokens, and changes, adds and drops comments, one of which holds a
/// conjunct at the first column. A digest of the text as written, or one that keeps the columns of either
/// list, changes.
#[test]
fn comments_and_blanks_alone_pass() {
    let tree = Tree::new("action-blanks");
    let read = || std::fs::read_to_string(tree.path(MODEL)).expect("the model reads");
    let before = read();
    tree.edit(
        MODEL,
        "CClose ==\n    \\* A client closes behind either count.\n    /\\ \\/ c = 1\n       \\/ c = 2\n    \
         /\\ c' = 0\n    /\\ UNCHANGED <<stop, o>>\n",
        "CClose   == (* Two counts\n/\\ c' = 7\n*)\n\n  /\\    \\/ c=1 \\* the first\n        \\/ c  =  2\n\n  \
         /\\ c'=0\n  /\\ UNCHANGED\n       <<stop,o>>\n",
    );
    assert_ne!(read(), before, "the body on disk changed");
    assert_eq!(tree.check(), lines(&[]));
}

#[test]
fn a_row_that_records_no_digest_of_its_action_is_refused() {
    let refusal = unrecorded(
        "CSend",
        "CSend ( i ) == o ' = i /\\ UNCHANGED << stop , c >>",
    );
    let tree = Tree::new("action-undigested");
    own(&tree, "CSend", |anchor| drop(anchor.remove("digest")));
    assert_eq!(tree.check(), lines(&[&refusal]));
    let tree = Tree::new("action-unanchored");
    tree.change_row("CSend", |rows, at| {
        object(&mut rows[at]).remove("anchors");
    });
    assert_eq!(tree.check(), lines(&[&refusal]));
}

#[test]
fn an_anchor_on_the_row_s_model_quotes_the_name_of_its_action() {
    let tree = Tree::new("action-quote");
    own(&tree, "CSend", |anchor| {
        anchor.insert("quote", string("CClose"))
    });
    assert_eq!(
        tree.check(),
        lines(&[&format!(
            "{MODEL} action CSend anchor 0: the quote 'CClose' on the row's own model is not the name of its \
             action"
        )])
    );
}

/// `Cap` stands defined above the action, whose record has a field of that name. A reader that takes each
/// word of the body for a reach takes the definition in and refuses its change.
#[test]
fn a_field_named_as_a_definition_reaches_none() {
    let tree = Tree::new("action-field");
    tree.edit(MODEL, "\nInit ==", "\nCap == 1\n\nInit ==");
    tree.edit(
        MODEL,
        "CSend(i) == o' = i /\\",
        "CSend(i) == o' = [Cap |-> i].Cap /\\",
    );
    let reading = "CSend ( i ) == o ' = [ Cap |-> i ] . Cap /\\ UNCHANGED << stop , c >>";
    own(&tree, "CSend", |anchor| {
        anchor.insert("digest", string(&sha256(reading)));
    });
    assert_eq!(tree.check(), lines(&[]));
    tree.edit(MODEL, "\nCap == 1\n", "\nCap == 2\n");
    assert_eq!(tree.check(), lines(&[]));
}

/// The model defines `later` below the action whose quantifier binds that name, the one order in which
/// TLA+ takes both. A walk that follows each name of the body takes the definition in and refuses its change.
#[test]
fn a_name_that_the_action_binds_reaches_no_definition() {
    let tree = Tree::new("action-bound");
    tree.edit(
        MODEL,
        "CSend(i) == o' = i /\\",
        "CSend(i) == \\E later \\in {i} : o' = later /\\",
    );
    tree.edit(MODEL, "\nNext ==\n", "\nlater == 3\n\nNext ==\n");
    let reading = "CSend ( i ) == \\E later \\in { i } : o ' = later /\\ UNCHANGED << stop , c >>";
    own(&tree, "CSend", |anchor| {
        anchor.insert("digest", string(&sha256(reading)));
    });
    assert_eq!(tree.check(), lines(&[]));
    tree.edit(MODEL, "later == 3\n", "later == 4\n");
    assert_eq!(tree.check(), lines(&[]));
}

/// The assumption is a unit of the module and no part of the definition above it, at each column. A reader
/// that ends a definition at the next line of the first column takes the indented one into `CExpire`.
#[test]
fn an_assumption_behind_an_action_is_no_part_of_it_at_any_column() {
    for column in ["", "  "] {
        let tree = Tree::new("action-unit");
        let action = "CExpire == stop' = TRUE /\\ UNCHANGED <<c, o>>\n";
        tree.edit(MODEL, action, &format!("{action}{column}ASSUME TRUE\n"));
        assert_eq!(tree.check(), lines(&[]), "{column:?}");
    }
}

/// The parameter of `CSend` has the name of an operator that a `RECURSIVE` line declares below. A reader that
/// takes such a line for the whole module takes the operator in and refuses its change.
#[test]
fn an_operator_declared_recursive_below_an_action_is_no_reach_of_it() {
    let tree = Tree::new("action-declared-below");
    tree.edit(
        MODEL,
        "CSend(i) == o' = i /\\",
        "CSend(Down) == o' = Down /\\",
    );
    tree.edit(
        MODEL,
        "\nNext ==\n",
        "\nRECURSIVE Down(_)\nDown(n) == IF n = 0 THEN 0 ELSE Down(n - 1)\n\nNext ==\n",
    );
    let reading = "CSend ( Down ) == o ' = Down /\\ UNCHANGED << stop , c >>";
    own(&tree, "CSend", |anchor| {
        anchor.insert("digest", string(&sha256(reading)));
    });
    assert_eq!(tree.check(), lines(&[]));
    tree.edit(MODEL, "THEN 0 ELSE", "THEN 1 ELSE");
    assert_eq!(tree.check(), lines(&[]));
}

/// `Op` is an operator and `Cap` a constant of the module `Other`, which the instance takes. A reader that
/// takes each name for one of this module takes the three definitions in and refuses their change.
#[test]
fn a_name_that_belongs_to_an_instance_reaches_no_definition() {
    let tree = Tree::new("action-instance");
    let held = |value: u8| format!("\nOp == {value}\nCap == {value}\nOther == {value}\n");
    let instance = "Inst == INSTANCE Other WITH Cap <- 3\n\nInit ==";
    tree.edit(MODEL, "\nInit ==", &format!("{}{instance}", held(1)));
    tree.edit(
        MODEL,
        "CSend(i) == o' = i /\\",
        "CSend(i) == o' = Inst!Op /\\",
    );
    let reading = "CSend ( i ) == o ' = Inst ! Op /\\ UNCHANGED << stop , c >>\n\
                   Inst == INSTANCE Other WITH Cap <- 3";
    own(&tree, "CSend", |anchor| {
        anchor.insert("digest", string(&sha256(reading)));
    });
    assert_eq!(tree.check(), lines(&[]));
    tree.edit(MODEL, &held(1), &held(2));
    assert_eq!(tree.check(), lines(&[]));
}
