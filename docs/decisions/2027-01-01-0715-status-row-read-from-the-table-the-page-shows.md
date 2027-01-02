# 2027-01-01. `readiness check` reads a page's row `Status` from the header table as the page shows it

`stated_status` of `crates/kestrike-tools/src/readiness/effect.rs` takes the
cells of the row `Status` from `header_cells` of that file. `header_cells`
is the reader of a runbook's header table that two checks share: the word `revisions` of the
tool `activation-records` reads the row `Revision` through it. Three
readings of `readiness check` change with it:

- A header line or a delimiter line that stands in a comment block or opens
  another block on the page (`BLOCK` of
  `crates/kestrike-tools/src/readiness/citations.rs`) opens no table: a line
  behind four blanks or a tab, and a delimiter line that opens as a list
  item, as `- | -` does. The text then states no status, and the rule
  compares nothing. Before, the two lines were read by their cells alone,
  and a `Status` row below them was compared.
- The table ends ahead of a row of more than 65,535 cells, and behind rows
  that leave more than 524,288 of its cells empty (`COLUMNS` and `PADDING` of
  `citations.rs`). A `Status` row behind that end is not compared. Before, it
  was.
- `HTML_OPENS` of `effect.rs` reads a tag's name in either case of its ASCII
  letters alone. A line led by `<` and a tag's name with U+017F in the place
  of an `s`, or U+212A in that of a `k`, is a row, and a `Status` row below it
  is compared. Before, such a line ended the table as the tag of the ASCII
  name does.

This amends the entry of 2026-12-22 in [Decisions](../DECISIONS.md) that
opens "`readiness check` refuses a runbook whose page states another status
than its index entry stores". That entry states how the table opens and
where its rows end, and none of the three. What else it says stands. It is
a change to what the tool checks, under the entry of 2026-11-27 there on
what a port keeps.

Reason: the rule compares what the page states. A renderer of CommonMark
with GitHub's tables shows code or a paragraph, and no table, where the
header line or the delimiter line stands behind four blanks; it ends a table
at those two counts of cells; and it takes a tag's name by its ASCII
letters. The word `revisions` needs the table and its end as the page has
them, and a second reader beside `stated_status` would hold one rule twice.

The first two changes pass a page that was refused: one that states
`VERIFIED` below such lines, or behind such an end, over an entry that
stores `DRAFT`. The third refuses a page that passed. No page of the tree
reads otherwise: each of the 31 files `RB-*.md` of `docs/runbooks/failover/`
opens its table with a header line and a delimiter line at the line's start,
in two of them behind the mark of a figure, which `judged` of `effect.rs`
takes out ahead of this reading. The only other lines led by `<` in these
files are two marks of that kind, and both stand below the table. None of the
files comes near either count of cells.

The cases. `a_header_line_with_no_outer_pipe_or_with_blanks_around_it_opens_the_table`
of `crates/kestrike-tools/src/readiness/entry_tests.rs` holds the rule to a table whose two lines stand behind three blanks, and to none where both lines or the delimiter line alone stand behind four. The two
other changes have no case of `readiness check` itself. Cases of the shared
reader hold them: `a_header_table_ends_at_the_page_s_limits_of_cells_and_of_empty_cells`
of `crates/kestrike-tools/src/tools/activation_records/runbook_tests.rs`, and
`a_row_that_opens_with_a_name_of_no_ascii_tag_ends_no_header_table` of
`crates/kestrike-tools/tests/activation_records/mod.rs`.
