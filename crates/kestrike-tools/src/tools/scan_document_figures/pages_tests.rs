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
        .map(|part| (part.line, part.mark.as_ref().map(|(kind, _)| *kind)))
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
    // A quoted paragraph goes on in a line with no quote sign, and a quote ends the paragraph above it.
    assert_eq!(readings("> Our drive took\n11 ms.\n"), [1]);
    assert_eq!(readings("It is so\n> our drive took 11 ms.\n"), [2]);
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
}

#[test]
fn a_fenced_block_ends_left_of_its_opening_line_and_that_line_is_judged_as_text() {
    for (text, held, unclosed) in [
        (
            "- Fixture\n\n  ~~~text\n  The timeout was 10 ms.\n\nOur drive took\n22 ms.\n",
            vec![4, 6],
            vec![],
        ),
        (
            " ~~~text\n The timeout was 10 ms.\n    ~~~\n ~~~\nOur drive took\n22 ms.\n",
            vec![2, 5],
            vec![],
        ),
        (
            "> ~~~text\n> The timeout was 10 ms.\n\nOur drive took\n22 ms.\n",
            vec![2, 4],
            vec![],
        ),
        (
            "- One.\n\n  ~~~\n> Our drive took\n> 22 ms.\n",
            vec![4],
            vec![],
        ),
        (
            "~~~\n    ~~~\n> ~~~\nit took\n22 ms\n~~~\nOur drive took\n22 ms.\n",
            vec![7],
            vec![],
        ),
        (
            "  ~~~\n  so\n~~~\nOur drive took\n22 ms.\n",
            vec![4],
            vec![1],
        ),
        ("One.\n\n~~~text\nOur drive took\n22 ms.\n", vec![], vec![3]),
        (
            "- ~~~text\n  so\n  ~~~\n  Our drive took\n  22 ms.\n\nNext.\n",
            vec![],
            vec![1],
        ),
        ("1. > ~~~\n   > so\n\nNext.\n", vec![], vec![1]),
    ] {
        assert_eq!(readings(text), held, "{text}");
        let open: Vec<usize> = page(text).unclosed.iter().map(|(line, _)| *line).collect();
        assert_eq!(open, unclosed, "{text}");
    }
}

#[test]
fn a_mark_covers_the_one_block_below_it_at_its_column_and_nothing_behind() {
    let bound = Some(Kind::Bound);
    let covered = |text: &str| {
        let read = page(text);
        assert!(
            read.untaken.is_empty() && read.unclosed.is_empty(),
            "{text}"
        );
        marks(&read)
    };
    for lead in ["", " ", "  ", "   "] {
        for (block, held) in [
            ("It was 11. It was\n  22.\n", vec![(2, bound), (2, bound)]),
            (
                "| A | B |\n| --- | --- |\n| 1 | 2 |\n",
                vec![(2, bound), (4, bound)],
            ),
            (
                "~~~text\nit took 11 ms\n\n- it took 22 ms\n~~~\n",
                vec![(3, bound), (5, bound)],
            ),
        ] {
            let text = format!("<!-- figures: bound -->\n{block}");
            let lines: Vec<String> = text.lines().map(|line| format!("{lead}{line}\n")).collect();
            let text = lines.concat();
            assert_eq!(covered(&text), held, "{text}");
            let behind = lines.len() + 2;
            let text = format!("{text}\nIt took 33 ms.\n");
            let held = [held, vec![(behind, None)]].concat();
            assert_eq!(covered(&text), held, "{text}");
        }
    }
    let item = "- One.\n\n  <!-- figures: bound -->\n  It was 11.\n\n- It took 22 ms.\n";
    assert_eq!(covered(item), [(1, None), (4, bound), (6, None)]);
    let fence = "<!-- figures: bound -->\n~~~\nit took 11 ms\n~~~\nIt took 22 ms.\n";
    assert_eq!(covered(fence), [(3, bound), (5, None)]);
    assert_eq!(super::marks(fence), [0]);
    assert_eq!(super::marks(item), [2]);
}

/// Each page with the line of its refused mark and the lines of its readings.
#[test]
fn a_mark_in_another_place_or_above_a_block_in_which_another_begins_is_refused_and_frees_nothing() {
    const MARK: &str = "<!-- figures: bound -->";
    for (text, line, held) in [
        ("    MARK\nOur drive took 22 ms.\n", 1, vec![2]),
        ("    MARK\n    Our drive took 22 ms.\n", 1, vec![2]),
        ("It is so.\nMARK\nIt took 11 ms.\n", 2, vec![3]),
        ("## Head\nMARK\nIt took 11 ms.\n", 2, vec![3]),
        ("> MARK\n> It took 11 ms.\n", 1, vec![2]),
        (">\nMARK\nIt took 11 ms.\n", 2, vec![3]),
        ("~~~\n\nMARK\nit took 11 ms\n~~~\n", 3, vec![4]),
        ("It is so. MARK\nIt took 11 ms.\n", 1, vec![1]),
        ("- MARK\n  It took 11 ms.\n", 1, vec![1]),
        (
            "| A | MARK |\n| --- | --- |\n| it took 11 ms | 2 |\n",
            1,
            vec![3],
        ),
        ("MARK\n\nIt took 11 ms.\n", 1, vec![3]),
        ("MARK\n  It took 11 ms.\n", 1, vec![2]),
        ("  MARK\nIt took 11 ms.\n", 1, vec![2]),
        ("MARK\n- It took 11 ms.\n", 1, vec![2]),
        ("MARK\n## It took 11 ms\n", 1, vec![2]),
        ("MARK\n> It took 11 ms.\n", 1, vec![2]),
        (
            "- One.\n\n  MARK\n  It was 10 ms.\n- It took 22 ms.\n",
            3,
            vec![4, 5],
        ),
        (
            "- One.\n\n  MARK\n  It was 10 ms.\nIt took 22 ms.\n",
            3,
            vec![4, 5],
        ),
        ("MARK\nIt was 10 ms.\n1. It took 22 ms.\n", 1, vec![2, 3]),
        (
            "MARK\n| A | B |\n| --- | --- |\n| a | it was 10 ms |\n<!-- end -->\nIt took 22 ms.\n",
            1,
            vec![4, 5],
        ),
        ("MARK\nIt was 10 ms\n===\nIt took 22 ms.\n", 1, vec![2, 4]),
        (
            "MARK\nIt was 10 ms.\n* * *\nIt took 22 ms.\n",
            1,
            vec![2, 4],
        ),
        (
            "MARK\nIt was 10 ms.\n## Head\nIt took 22 ms.\n",
            1,
            vec![2, 4],
        ),
        ("MARK\nIt was 10 ms.\n> It took 22 ms.\n", 1, vec![2, 3]),
        (
            "MARK\nIt was 10 ms.\n~~~\nit took 22 ms\n~~~\n",
            1,
            vec![2, 4],
        ),
        (
            "MARK\n ~~~text\n It was 10 ms.\n    ~~~\n ~~~\nOur drive took\n22 ms.\n",
            1,
            vec![3, 6],
        ),
        (
            "MARK\n~~~\nit was 10 ms\n  ~~~\nIt took 22 ms.\n",
            1,
            vec![3, 5],
        ),
        (
            "- One.\n\n  MARK\n  ~~~\n  it was 10 ms\n\nOur drive took\n22 ms.\n",
            3,
            vec![5, 7],
        ),
        ("MARK\n~~~\nit took 11 ms\n", 1, vec![3]),
        (
            "- One.\n\n  MARK\n  ~~~\n  it was 10 ms\nOur drive took\n22 ms.\n  ~~~\n  so\n  ~~~\n",
            3,
            vec![5, 6],
        ),
        ("~~~\n\nMARK\nit took 11 ms\n\n~~~\n", 3, vec![4]),
    ] {
        let text = text.replace("MARK", MARK);
        let read = page(&text);
        let untaken: Vec<usize> = read.untaken.iter().map(|(line, _)| *line).collect();
        assert_eq!(untaken, [line], "{text}");
        assert!(read.parts.iter().all(|part| part.mark.is_none()), "{text}");
        assert_eq!(readings(&text), held, "{text}");
    }
}

#[test]
fn what_stands_in_the_place_of_a_comment_or_a_code_span_is_no_name() {
    for text in [
        "After restart, <!-- retry count -->3 of the 10 requests were late.\n",
        "After restart, <!-- figures: bound -->3 of the 10 requests were late.\n",
        "After restart, <!-- retry count -->1e2 of the 110 requests were late.\n",
        "After restart, `gets`-3 of the 10 requests were late.\n",
    ] {
        assert_eq!(readings(text), [1], "{text}");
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
fn a_mark_of_another_form_is_untaken_and_frees_nothing() {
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
        ("<!-- figures: bound\n-->\nIt was 11.\n", 1),
    ] {
        let read = page(text);
        let untaken: Vec<usize> = read.untaken.iter().map(|(line, _)| *line).collect();
        assert_eq!(untaken, [line], "{text}");
        assert!(read.parts.iter().all(|part| part.mark.is_none()), "{text}");
    }
    let twice = page("<!-- figures: bound -->\n<!-- figures: input -->\nIt was 11.\n");
    assert_eq!(twice.untaken.len(), 2);
    for named in [
        "A page sets `<!-- figures: bound -->` ahead of it.\n",
        "| Mark | So |\n| --- | --- |\n| `<!-- figures: bound -->` | a bound |\n",
    ] {
        assert!(page(named).untaken.is_empty(), "{named}");
    }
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
