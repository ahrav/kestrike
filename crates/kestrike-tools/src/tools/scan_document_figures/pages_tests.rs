use super::{Kind, Page, page};

fn readings(text: &str) -> Vec<usize> {
    let parts = page(text).parts.into_iter();
    parts
        .filter(|part| part.reading)
        .map(|part| part.line)
        .collect()
}

fn marks(read: &Page) -> Vec<(usize, Option<Kind>)> {
    read.parts
        .iter()
        .map(|part| (part.line, part.mark))
        .collect()
}

#[test]
fn a_sentence_broken_over_lines_is_judged_whole_at_the_line_where_it_begins() {
    let text = "# Head\n\nThe owner is alone. Sent all that it takes, the owner wrote 1,111,\n\
                2,222 and 3,333 MB/s. A pass\nholds 22 blocks.\n";
    let read = page(text);
    let told: Vec<(usize, &str, bool)> = read
        .parts
        .iter()
        .map(|part| (part.line, part.text.as_str(), part.reading))
        .collect();
    assert_eq!(
        told,
        [
            (1, "# Head", false),
            (3, "The owner is alone.", false),
            (
                3,
                "Sent all that it takes, the owner wrote 1,111, 2,222 and 3,333 MB/s.",
                true
            ),
            (4, "A pass holds 22 blocks.", false),
        ]
    );
}

#[test]
fn a_sentence_ends_behind_its_closing_signs_and_at_no_abbreviation() {
    let ends = |text: &str| -> Vec<String> {
        let parts = page(text).parts.into_iter();
        parts.map(|part| part.text).collect()
    };
    assert_eq!(
        ends("**Plan at most 1,111.** Then stop. `keys` holds 2.5. 3 more follow."),
        [
            "**Plan at most 1,111.**",
            "Then stop.",
            "`keys` holds 2.5.",
            "3 more follow."
        ]
    );
    let whole = "The pass took, e.g. 11 ms, on `a. B` and no. more.";
    assert_eq!(ends(whole), [whole]);
}

#[test]
fn list_items_and_headings_are_apart_from_the_text_around_them() {
    let text = "The owner took\n- 11 ms\n- and wrote for\n  22 ms\n## At 33 ms\nit was so\n";
    assert_eq!(readings(text), [3]);
    let ranked = format!("The owner took\n{RANK}1 of the drives for 11 ms\n");
    assert_eq!(readings(&ranked), [1]);
}

#[test]
fn a_table_whose_head_names_a_reading_with_its_unit_refuses_each_row_with_a_number_below() {
    let text = "Owners and times:\n\n| Owners | 99th percentile, us |\n| ---: | --- |\n\
                | 4 | 22.2 |\n| 8 | not read |\n\n| Owners | As read |\n|---|---|\n| 4 | 1,111 |\n";
    assert_eq!(readings(text), [5, 10]);
}

#[test]
fn a_table_with_its_unit_in_the_cells_is_refused_by_the_sentence_that_introduces_it() {
    let rows = "| Objects | Small pages |\n| --- | --- |\n| 1,111 | 2.2 us |\n| many | none |\n";
    assert_eq!(
        readings(&format!("A lookup took these times:\n\n{rows}")),
        [5]
    );
    let bound = format!("A lookup ends within these times:\n\n{rows}");
    assert_eq!(readings(&bound), Vec::<usize>::new());
    let past = format!("A lookup took these times:\n\nThe plan bounds them.\n\n{rows}");
    assert_eq!(readings(&past), Vec::<usize>::new());
}

#[test]
fn a_cell_stands_below_its_own_head_whatever_signs_the_row_holds() {
    let head = "| Case | Median (ms) | Rows |\n| --- | --- | --- |\n";
    for row in [
        r"| PUT \| GET | 11 | 4 |",
        r"| `PUT \| GET` | 11 | 4 |",
        "|| 11 | 4 |",
        "|| 11 | 4",
        "| | 11 |",
        "| PUT | **11** | 4 |",
        "| PUT | _11_ | 4 |",
        "PUT | 11 | 4",
    ] {
        assert_eq!(readings(&format!("{head}{row}\n")), [3], "{row}");
    }
    for row in [
        r"| PUT \| GET | none | 4 |",
        "|| none | 4 |",
        "| 4 | none | 4 |",
        r"| a \\| none | 4 |",
        "| PUT `| none |` 4 |",
    ] {
        assert_eq!(
            readings(&format!("{head}{row}\n")),
            Vec::<usize>::new(),
            "{row}"
        );
    }
}

/// The sign ahead of a rank's number, which also opens a heading.
const RANK: char = '#';

#[test]
fn a_row_that_opens_with_a_rank_stands_in_its_table_and_a_heading_ends_the_table() {
    let table = format!("Rank | Median (ms)\n--- | ---\n{RANK}1 | 11\n");
    for (rows, held) in [
        (format!("{RANK}2 | 22\n"), vec![3, 4]),
        ("####### | 22\n".to_owned(), vec![3, 4]),
        ("# Head | 22\n".to_owned(), vec![3]),
        ("###### Head | 22\n".to_owned(), vec![3]),
        ("#\n33 | 22\n".to_owned(), vec![3]),
        (format!("> {RANK}2 | 22\n"), vec![3]),
        ("---\n33 | 22\n".to_owned(), vec![3]),
    ] {
        assert_eq!(readings(&format!("{table}{rows}")), held, "{rows}");
    }
}

#[test]
fn the_rows_of_one_table_share_the_text_they_stand_under() {
    let table = "| Case | Median (ms) |\n| --- | --- |\n| GET | 11 |\n| PUT | 22 |\n";
    let read = page(&format!("It was so:\n\n{table}\nAs here:\n\n{table}"));
    let under = |line: usize| {
        let mut parts = read.parts.iter();
        let part = parts.find(|part| part.line == line);
        &part.expect("a row stands there").under
    };
    assert!(std::rc::Rc::ptr_eq(under(5), under(6)));
    assert_eq!(&**under(6), "It was so:\n| Case | Median (ms) |");
    assert_eq!(&**under(12), "As here:\n| Case | Median (ms) |");
}

#[test]
fn a_column_whose_head_states_a_size_as_its_unit_holds_no_reading() {
    let below = |head: &str| readings(&format!("| Case | {head} |\n| --- | --- |\n| GET | 11 |\n"));
    for head in [
        "Median object size (KiB)",
        "Median object size, bytes",
        "Median object in KiB",
    ] {
        assert_eq!(below(head), Vec::<usize>::new(), "{head}");
    }
    for head in ["Median rate (KiB/s)", "Median of reads of 4 KiB"] {
        assert_eq!(below(head), [3], "{head}");
    }
}

#[test]
fn a_cell_that_tells_of_a_run_is_a_reading_under_any_head() {
    let text = "| Kind | Limit |\n| --- | --- |\n| `nvme` | its thread, which took 11 us |\n\
                | `ebs` | 22 commands |\n";
    assert_eq!(readings(text), [3]);
}

#[test]
fn a_cell_of_prose_is_judged_sentence_by_sentence() {
    let text = "| Row | Meaning |\n| --- | --- |\n\
                | a | The page was read. It ends within 11 ms. |\n\
                | b | It ends. The page was read in 11 ms. |\n\n\
                | Step | Reading |\n| --- | --- |\n| a | the 4 rows that the page lists |\n";
    assert_eq!(readings(text), [4]);
}

#[test]
fn a_fenced_line_is_judged_alone_and_a_longer_fence_holds_a_shorter_one() {
    let text = "````text\n```\nthe pass took\n11 ms\nit took 22 ms\n````\nIt took 33 ms.\n";
    assert_eq!(readings(text), [5, 7]);
    let marked = "```\n<!-- figures: bound -->\nit took 22 ms\n```\n";
    let read = page(marked);
    assert_eq!(marks(&read), [(2, None), (3, None)]);
    assert!(read.untaken.is_empty());
}

#[test]
fn a_mark_holds_to_the_next_blank_line() {
    let bound = Some(Kind::Bound);
    let text = "First.\n\n<!-- figures: bound -->\nIt was 11. It was\n22.\n\nIt was 33.\n\n\
                <!-- figures: input -->\n| A |\n| --- |\n| 1 |\n";
    let with_pipes = text.replace("| --- |", "| --- | --- |");
    for text in [text, with_pipes.as_str()] {
        let read = page(text);
        assert_eq!(
            marks(&read),
            [
                (1, None),
                (4, bound),
                (4, bound),
                (7, None),
                (10, Some(Kind::Input)),
                (12, Some(Kind::Input)),
            ]
        );
        assert!(read.untaken.is_empty());
    }
}

#[test]
fn a_mark_directly_ahead_of_a_fenced_block_or_a_heading_holds_to_its_end_alone() {
    let bound = Some(Kind::Bound);
    for (text, held) in [
        (
            "```\nit took 11 ms\n\nit took 22 ms\n```\nIt took 33 ms.\n",
            vec![(3, bound), (5, bound), (7, None)],
        ),
        (
            "~~~text\nit took 11 ms\n~~~\n```\nit took 22 ms\n```\n",
            vec![(3, bound), (6, None)],
        ),
        (
            "## It took 11 ms\nIt took 22 ms.\n",
            vec![(2, bound), (3, None)],
        ),
        (
            "## It took 11 ms\n## It took 22 ms\n",
            vec![(2, bound), (3, None)],
        ),
    ] {
        let read = page(&format!("<!-- figures: bound -->\n{text}"));
        assert_eq!(marks(&read), held, "{text}");
        assert!(read.untaken.is_empty(), "{text}");
    }
}

#[test]
fn a_marked_fenced_block_ends_with_its_quote_and_at_no_sign_of_another_depth_or_indent() {
    let bound = Some(Kind::Bound);
    for (text, held) in [
        (
            "> <!-- figures: bound -->\n> ~~~text\n> It was 10 ms.\n\nThe drive took\n22 ms.\n",
            vec![(3, bound), (5, None)],
        ),
        (
            "> <!-- figures: bound -->\n> ~~~text\n> It was 10 ms.\nIt took 22 ms.\n",
            vec![(3, bound), (4, None)],
        ),
        (
            "<!-- figures: bound -->\n~~~\n    ~~~\n> ~~~\nIt was 10 ms.\n~~~\nIt took 22 ms.\n",
            vec![(3, bound), (4, bound), (5, bound), (7, None)],
        ),
        (
            "- One.\n  <!-- figures: bound -->\n\n  <!-- figures: bound -->\n  ~~~\n  It was 10 ms.\n\nIt took 22 ms.\n",
            vec![(1, None), (6, bound), (8, None)],
        ),
    ] {
        assert_eq!(marks(&page(text)), held, "{text}");
    }
}

#[test]
fn a_mark_ends_at_an_underline_a_rule_and_a_change_of_the_quote_s_depth() {
    let bound = Some(Kind::Bound);
    for (text, held) in [
        (
            "It was 10 ms\n===\nIt took 22 ms.\n",
            vec![(2, bound), (4, None)],
        ),
        (
            "It was 10 ms\n---\nIt took 22 ms.\n",
            vec![(2, bound), (4, None)],
        ),
        (
            "It was 10 ms.\n* * *\nIt took 22 ms.\n",
            vec![(2, bound), (4, None)],
        ),
        (
            "It was 10 ms.\n> It took 22 ms.\n",
            vec![(2, bound), (3, None)],
        ),
    ] {
        let read = page(&format!("<!-- figures: bound -->\n{text}"));
        assert_eq!(marks(&read), held, "{text}");
        assert_eq!(read.parts.iter().filter(|part| part.reading).count(), 2);
    }
    // The line behind the quote goes on with its paragraph, so no sentence of that paragraph is freed.
    let read = page("> <!-- figures: bound -->\n> The drive took\n22 ms.\n");
    assert_eq!(marks(&read), [(2, None)]);
    assert!(read.parts[0].reading);
    let apart = page("> <!-- figures: bound -->\nIt took 22 ms.\n");
    assert_eq!((marks(&apart), apart.untaken.len()), (vec![(2, None)], 1));
}

#[test]
fn a_mark_ahead_of_a_paragraph_or_a_table_frees_no_fenced_block_or_heading_behind_it() {
    let table = "| A | B |\n| --- | --- |\n| a | b |\n";
    for block in ["It was so.\n", table] {
        for behind in ["```\nit took 11 ms\n```\n", "## It took 11 ms\n"] {
            let text = format!("<!-- figures: bound -->\n{block}{behind}");
            let read = page(&text);
            assert!(read.untaken.is_empty(), "{text}");
            let reading = read.parts.iter().find(|part| part.reading);
            assert_eq!(reading.map(|part| part.mark), Some(None), "{text}");
        }
    }
}

#[test]
fn a_comment_that_speaks_of_figures_is_no_mark() {
    for comment in [
        "<!-- Update figures after review. -->",
        "<!-- figures of the run stand elsewhere -->",
        "<!-- The figures: none. -->",
    ] {
        let read = page(&format!("{comment}\nIt was 11.\n"));
        assert!(read.untaken.is_empty(), "{comment}");
        assert!(
            read.parts.iter().all(|part| part.mark.is_none()),
            "{comment}"
        );
    }
}

#[test]
fn a_mark_stands_directly_ahead_of_a_block_in_a_list_a_quotation_or_under_a_heading() {
    for text in [
        "- One.\n\n  <!-- figures: simulated host::a_case -->\n  It was 11.\n",
        "> <!-- figures: simulated host::a_case -->\n> It was 11.\n",
        "## Head\n<!-- figures: simulated host::a_case -->\nIt was 11.\n",
    ] {
        let read = page(text);
        let last = read.parts.last().expect("the page holds a sentence");
        assert_eq!(last.mark, Some(Kind::Simulated), "{text}");
        assert!(read.untaken.is_empty(), "{text}");
    }
}

#[test]
fn a_mark_of_another_form_or_place_is_untaken_and_frees_nothing() {
    for (text, line) in [
        ("<!-- figures: measured -->\nIt was 11.\n", 1),
        ("<!-- figures: Bound -->\nIt was 11.\n", 1),
        ("<!--figures: bound-->\nIt was 11.\n", 1),
        ("<!-- figure: bound -->\nIt was 11.\n", 1),
        ("<!-- figures bound -->\nIt was 11.\n", 1),
        ("<!-- figures: bound, input -->\nIt was 11.\n", 1),
        ("<!-- figures: bound host::a_case -->\nIt was 11.\n", 1),
        ("<!-- figures: simulated -->\nIt was 11.\n", 1),
        ("<!-- figures: simulated a_case -->\nIt was 11.\n", 1),
        ("<!-- figures: simulated MODULE::CASE -->\nIt was 11.\n", 1),
        (
            "<!-- figures: simulated host::a_case host::other -->\nIt was 11.\n",
            1,
        ),
        ("<!-- figures: bound --> It was 11.\n", 1),
        ("<!-- figures: bound -->\n\nIt was 11.\n", 1),
        ("So it is.\n<!-- figures: bound -->\nIt was 11.\n", 2),
    ] {
        let read = page(text);
        let untaken: Vec<usize> = read.untaken.iter().map(|(line, _)| *line).collect();
        assert_eq!(untaken, [line], "{text}");
        assert!(read.parts.iter().all(|part| part.mark.is_none()), "{text}");
    }
    let twice = page("<!-- figures: bound -->\n<!-- figures: input -->\nIt was 11.\n");
    assert_eq!(twice.untaken.len(), 1);
    let named = page("A page sets `<!-- figures: bound -->` ahead of it.\n");
    assert!(named.untaken.is_empty());
}

const FREE: [(Kind, bool, &str); 25] = [
    (
        Kind::Bound,
        false,
        "The call ends within 4,000 microseconds.",
    ),
    (Kind::Bound, false, "A put waits for a run, 66 ms at most."),
    (
        Kind::Bound,
        false,
        "The journal keeps 8 sealed blocks where the volume states no rate.",
    ),
    (
        Kind::Bound,
        true,
        "The plan was given a limit of 4,096 keys a second by the code.",
    ),
    (
        Kind::Bound,
        true,
        "The bound of 11 ms stood in the file from the start.",
    ),
    (
        Kind::Input,
        false,
        "One run each, with 11 clients of 22 slots.",
    ),
    (
        Kind::Input,
        false,
        "Uploads of 1,000 bytes flat out, each evicting one object.",
    ),
    (
        Kind::Input,
        true,
        "On one drive, two lives of each build and 22 minutes of uploads.",
    ),
    (
        Kind::Input,
        true,
        "The client was asked for 1,111 gets a second for 22 s.",
    ),
    (
        Kind::Input,
        false,
        "Objects of 111 and 2,222 bytes were read in ten pairs.",
    ),
    (
        Kind::ToolTime,
        false,
        "The suite ends in about 11 minutes on a quiet host.",
    ),
    (
        Kind::ToolTime,
        false,
        "A clean build takes 222 s with a warm registry.",
    ),
    (Kind::ToolTime, true, "The proof took 33 minutes."),
    (
        Kind::ToolTime,
        true,
        "The case ran 2.2 s and its build 11 s.",
    ),
    (
        Kind::ToolTime,
        true,
        "One scan of the tree took 1.1 s, so 222 scans end in four minutes.",
    ),
    (
        Kind::FaultOutcome,
        false,
        "A crash can take the writes of the last 22 ms.",
    ),
    (
        Kind::FaultOutcome,
        false,
        "Behind a power cut 11 of 22 acknowledged writes are gone.",
    ),
    (
        Kind::FaultOutcome,
        true,
        "The crash lost up to 33 ms of acknowledged writes.",
    ),
    (
        Kind::FaultOutcome,
        false,
        "The kill left 11 blocks of the journal torn.",
    ),
    (
        Kind::FaultOutcome,
        false,
        "Behind the cut the start was refused 2 times.",
    ),
    (
        Kind::Simulated,
        false,
        "On the simulated clock the wait ends behind 1.1 s.",
    ),
    (
        Kind::Simulated,
        false,
        "A simulated owner leaves a wait of 2.2 s in each pass.",
    ),
    (
        Kind::Simulated,
        true,
        "On a simulated drive the longest upload waited 2.2 s.",
    ),
    (
        Kind::Simulated,
        true,
        "In simulation the 99th percentile was back 11 ms behind the stop.",
    ),
    (
        Kind::Simulated,
        true,
        "A simulated owner took 1,111 fills a second for 6 s.",
    ),
];

#[test]
fn five_figures_of_each_free_kind_pass_and_those_that_tell_of_a_run_need_the_kind_s_mark() {
    for kind in Kind::ALL {
        assert_eq!(FREE.iter().filter(|(free, ..)| *free == kind).count(), 5);
    }
    for (kind, marked, text) in FREE {
        let bare = page(text);
        assert_eq!(bare.parts.len(), 1, "{text}");
        assert_eq!(bare.parts[0].reading, marked, "{text}");
        let mark = kind.mark().replace("MODULE::CASE", "host::a_case");
        let read = page(&format!("{mark}\n{text}\n"));
        assert_eq!(marks(&read), [(2, Some(kind))], "{text}");
        assert!(read.untaken.is_empty(), "{text}");
    }
}
