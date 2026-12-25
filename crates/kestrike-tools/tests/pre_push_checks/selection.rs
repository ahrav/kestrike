//! Rows of the checks a plan selects from a tip's tree: the ignore spans of changed Rust files, the links
//! registry, the files a check asks the tip for, and the union of a tip's lines. Each reuses the input of
//! the hook case it is named for.

use kestrike_tools::hook::Check;

use super::guard::contract;
use super::lines::{assert_plan, fixture, plan_row};
use super::push::LINKS_REGISTRY;
use super::repository::{Repository, ZERO, child, id};
use super::sent::tracks_an_unrelated_root;

const SELECTION: [Check; 2] = [Check::SelectTests, Check::Admit];

/// `pair` commits `before` and then `after` on the fixture, plans the second over the first, and fails
/// unless the tip gets `expected`, or no check where `expected` is empty.
fn pair(
    name: &str,
    test: &str,
    before: &[(&str, &str)],
    after: &[(&str, &str)],
    expected: &[Check],
) {
    let (repository, _) = fixture(name);
    let base = repository.commit(before);
    let head = repository.commit(after);
    let planned: &[(&str, &[Check])] = if expected.is_empty() {
        &[]
    } else {
        &[(&head, expected)]
    };
    assert_plan(&repository, test, &[(&head, &base)], planned);
}

/// An added ignore attribute changes the file's spans and selects the selection checks.
#[test]
fn an_ignore_attribute_change_runs_selection_checks() {
    if child().is_some() {
        return plan_row();
    }
    pair(
        "ignore-added",
        &id(
            module_path!(),
            "an_ignore_attribute_change_runs_selection_checks",
        ),
        &[("crates/plain.rs", "fn t() {}\n")],
        &[("crates/plain.rs", "#[ignore = \"slow\"]\nfn t() {}\n")],
        &SELECTION,
    );
}

/// An edit beside an ignored test leaves each span equal and selects nothing.
#[test]
fn an_edit_beside_an_ignored_test_runs_no_check() {
    if child().is_some() {
        return plan_row();
    }
    pair(
        "edit-beside",
        &id(
            module_path!(),
            "an_edit_beside_an_ignored_test_runs_no_check",
        ),
        &[("crates/plain.rs", "#[ignore = \"slow\"]\nfn churn() {}\n")],
        &[(
            "crates/plain.rs",
            "fn helper() {}\n\n#[ignore = \"slow\"]\nfn churn() { helper() }\n",
        )],
        &[],
    );
}

/// A renamed ignored test behind a `should_panic` that holds `fn sentinel` changes its span.
#[test]
fn renaming_an_ignored_test_behind_another_attribute_runs_selection_checks() {
    if child().is_some() {
        return plan_row();
    }
    let attributes = "#[ignore = \"slow\"]\n#[should_panic(expected = \"fn sentinel\")]\n";
    pair(
        "rename-behind",
        &id(
            module_path!(),
            "renaming_an_ignored_test_behind_another_attribute_runs_selection_checks",
        ),
        &[("crates/plain.rs", &format!("{attributes}fn churn() {{}}\n"))],
        &[(
            "crates/plain.rs",
            &format!("{attributes}fn churn_renamed() {{}}\n"),
        )],
        &SELECTION,
    );
}

/// A deleted file reads as empty text at the tip, so its ignored test's span is gone.
#[test]
fn deleting_a_file_with_an_ignored_test_runs_selection_checks() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, _) = fixture("delete-ignored");
    let base = repository.commit(&[("crates/plain.rs", "#[ignore = \"slow\"]\nfn churn() {}\n")]);
    repository.git(&["rm", "-q", "crates/plain.rs"]);
    let head = repository.commit(&[]);
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "deleting_a_file_with_an_ignored_test_runs_selection_checks",
        ),
        &[(&head, &base)],
        &[(&head, &SELECTION)],
    );
}

/// A changed Rust path that holds a line feed selects the selection checks without a read.
#[test]
fn a_rust_path_holding_a_line_feed_runs_selection_checks() {
    if child().is_some() {
        return plan_row();
    }
    pair(
        "line-feed-path",
        &id(
            module_path!(),
            "a_rust_path_holding_a_line_feed_runs_selection_checks",
        ),
        &[],
        &[("crates/a\nb.rs", "fn t() {}\n")],
        &SELECTION,
    );
}

fn links(repository: &Repository) -> String {
    repository.commit(&[
        ("verification/models/links.json", LINKS_REGISTRY),
        ("tla/Lifecycle.tla", "Next == A\n"),
        ("tla/Other.tla", "o\n"),
        ("crates/cited.rs", "fn a() {}\n"),
    ])
}

#[test]
fn each_links_input_runs_its_checks() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, _) = fixture("links-inputs");
    let base = links(&repository);
    let mut lines = Vec::new();
    for path in [
        "verification/models/links.json",
        "crates/cited.rs",
        "tla/Other.tla",
        "crates/kestrike-tools/src/tla_check/properties.rs",
        "tla/Lifecycle.tla",
        "crates/kestrike-tools/src/links/check.rs",
        "crates/kestrike-tools/tests/model_links/runs.rs",
        "crates/kestrike-tools/src/acceptance/mod.rs",
    ] {
        repository.git(&["checkout", "-q", "--detach", &base]);
        let text = std::fs::read_to_string(repository.top.join(path)).unwrap_or_default();
        lines.push(repository.commit(&[(path, &format!("{text}\n"))]));
    }
    let pushed: Vec<(&str, &str)> = lines
        .iter()
        .map(|tip| (tip.as_str(), base.as_str()))
        .collect();
    let check = [Check::Links];
    let loaded = [
        Check::SelectTests,
        Check::Admit,
        Check::Links,
        Check::TlaCheck,
    ];
    assert_plan(
        &repository,
        &id(module_path!(), "each_links_input_runs_its_checks"),
        &pushed,
        &[
            (&lines[0], &check),
            (&lines[1], &check),
            (&lines[2], &[Check::SelectTests, Check::Admit]),
            (&lines[3], &loaded),
            (&lines[4], &[Check::SelectTests, Check::Admit, Check::Links]),
            (&lines[5], &[Check::Links, Check::LinksSelfTest]),
            (&lines[6], &[Check::LinksSelfTest]),
            (&lines[7], &check),
        ],
    );
}

/// Removing the registry selects `Links`. Removing it with the links module selects `Links` and
/// `LinksSelfTest`. Moving the registry unchanged selects `Links`, because the planner reads the source
/// and the destination as separate changed paths.
#[test]
fn a_push_that_removes_the_links_registry_runs_the_links_check_of_a_tip_that_keeps_it() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, _) = fixture("links-removed");
    links(&repository);
    let module = "crates/kestrike-tools/src/links/mod.rs";
    let base = repository.commit(&[(module, "")]);
    repository.git(&["rm", "-q", "--", "verification/models/links.json"]);
    let kept = repository.commit(&[]);
    repository.git(&["checkout", "-q", "--detach", &base]);
    repository.git(&["rm", "-q", "--", "verification/models/links.json", module]);
    let gone = repository.commit(&[]);
    repository.git(&["checkout", "-q", "--detach", &base]);
    repository.git(&["config", "diff.renames", "true"]);
    repository.git(&[
        "mv",
        "verification/models/links.json",
        "verification/models/moved.json",
    ]);
    let renamed = repository.commit(&[]);
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "a_push_that_removes_the_links_registry_runs_the_links_check_of_a_tip_that_keeps_it",
        ),
        &[(&kept, &base), (&gone, &base), (&renamed, &base)],
        &[
            (&kept, &[Check::Links]),
            (&gone, &[Check::Links, Check::LinksSelfTest]),
            (&renamed, &[Check::Links]),
        ],
    );
}

/// With no comparison base, the planner always selects `SelectTests`, `Admit` and `Reconcile`. It
/// selects `Links` when the tip holds the links registry or the links tool, and each check whose file
/// the tip holds, the replay only beside the contract.
#[test]
fn a_new_branch_without_origin_main_runs_the_contract_checks_its_tip_holds() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, _) = fixture("no-base-held");
    let base = contract(&repository);
    let full = repository.commit(&[
        ("crates/kestrike-tools/tests/gameday_judge.rs", ""),
        (
            "crates/kestrike-tools/tests/host_stop_controller/mod.rs",
            "",
        ),
    ]);
    repository.git(&["rm", "-q", "--", "chaos/ledger.json"]);
    let unledgered = repository.commit(&[]);
    repository.git(&["checkout", "-q", "--detach", &base]);
    let linked = links(&repository);
    repository.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| repository.git(args));
    let every = [Check::SelectTests, Check::Admit, Check::Reconcile];
    let with = |more: &[Check]| every.iter().chain(more).copied().collect::<Vec<_>>();
    let all = with(&[
        Check::Contract,
        Check::Replay,
        Check::Judges,
        Check::Gameday,
        Check::HostStop,
    ]);
    let unledgered_checks = with(&[Check::Judges, Check::Gameday, Check::HostStop]);
    let linked_checks = with(&[Check::Links, Check::Contract, Check::Replay, Check::Judges]);
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "a_new_branch_without_origin_main_runs_the_contract_checks_its_tip_holds",
        ),
        &[(&full, ZERO), (&unledgered, ZERO), (&linked, ZERO)],
        &[
            (&full, &all),
            (&unledgered, &unledgered_checks),
            (&linked, &linked_checks),
        ],
    );
}

#[test]
fn each_validator_dependency_alone_selects_both_rows_at_the_pushed_tip() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, _) = fixture("validator-input");
    contract(&repository);
    let frozen = "frozen_paths:\n  - ./outside//contract/\n";
    let mut base = repository.commit(&[("chaos/project.yaml", frozen)]);
    let mut pairs = Vec::new();
    for path in [
        "crates/kestrike-tools/src/json.rs",
        "crates/kestrike-tools/src/args.rs",
        "crates/kestrike-tools/src/git.rs",
        "crates/kestrike-tools/src/paths.rs",
        "crates/kestrike-tools/src/main.rs",
        "crates/kestrike-tools/src/future/input.rs",
        "Cargo.toml",
        "Cargo.lock",
        "crates/kestrike-tools/Cargo.toml",
        "crates/kestrike-tools/build.rs",
        ".cargo/changed.toml",
        "scripts/tool.sh",
        "rust-toolchain",
        "rust-toolchain.toml",
        ".github/workflows/agent-checks.yml",
        "outside/contract/member",
        "crates/kestrike-tools/src/tools/chaos_judge_validity.rs",
        "crates/campaign-supervisor/src/campaign/calibration/controls.rs",
        "crates/campaign-supervisor/src/campaign/seeds/required.rs",
        "crates/campaign-supervisor/src/campaign/seeds.rs",
        "crates/campaign-supervisor/src/protocol/summary.rs",
        "chaos/runs/new/run.json",
        "chaos/READINESS.md",
    ] {
        let head = repository.commit(&[(path, "one change\n")]);
        let mut checks = Vec::new();
        if path == ".github/workflows/agent-checks.yml" {
            checks.extend(SELECTION);
        }
        if path.starts_with("crates/kestrike-tools/src/") {
            checks.push(Check::Links);
        }
        checks.push(Check::Contract);
        if path.starts_with("chaos/") {
            checks.push(Check::Replay);
        }
        checks.push(Check::Judges);
        pairs.push((head.clone(), base, checks));
        base = head;
    }
    // The checkout names another freeze while the child plans the earlier tips.
    repository.commit(&[("chaos/project.yaml", super::chaos_checks::PROJECT)]);
    let lines: Vec<_> = pairs
        .iter()
        .map(|(h, b, _)| (h.as_str(), b.as_str()))
        .collect();
    let expected: Vec<_> = pairs
        .iter()
        .map(|(h, _, c)| (h.as_str(), c.as_slice()))
        .collect();
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "each_validator_dependency_alone_selects_both_rows_at_the_pushed_tip",
        ),
        &lines,
        &expected,
    );
}

const CONTROLS: &str = "crates/campaign-supervisor/src/campaign/calibration/controls.rs";

/// A change to the controls selects the contract row and, while the tip holds the judges, their cases.
#[test]
fn a_change_to_the_calibration_controls_runs_the_judges_test_of_a_tip_that_holds_it() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, _) = fixture("controls");
    let base = contract(&repository);
    let held = repository.commit(&[(CONTROLS, "depth, n and k\n")]);
    repository.git(&["checkout", "-q", "--detach", &base]);
    repository.git(&["rm", "-q", "--", super::chaos_checks::JUDGES]);
    let start = repository.commit(&[]);
    let lacking = repository.commit(&[(CONTROLS, "depth, n and k\n")]);
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "a_change_to_the_calibration_controls_runs_the_judges_test_of_a_tip_that_holds_it",
        ),
        &[(&held, &base), (&lacking, &start)],
        &[
            (&held, &[Check::Contract, Check::Judges]),
            (&lacking, &[Check::Contract]),
        ],
    );
}

/// A change to a file the host stop controller's cases read runs them only at a tip that holds them; a tip
/// that holds another file of the cases' directory and not their root file runs nothing for the row. That
/// file enters in the commit that is its pair's base, outside the pair's changed paths, since a change
/// under the cases' directory runs the row at any tip.
#[test]
fn the_hook_runs_the_host_stop_self_test_only_at_a_tip_that_holds_it() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, base) = fixture("host-stop");
    let fixture = "scripts/host-stop-fixtures/operator.json";
    let unheld = repository.commit(&[(fixture, "{}\n")]);
    let sibling = repository.commit(&[(
        "crates/kestrike-tools/tests/host_stop_controller/started.rs",
        "",
    )]);
    let sibling_head = repository.commit(&[(fixture, "{\"y\": 1}\n")]);
    let held = repository.commit(&[(
        "crates/kestrike-tools/tests/host_stop_controller/mod.rs",
        "",
    )]);
    let head = repository.commit(&[(fixture, "{\"x\": 1}\n")]);
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "the_hook_runs_the_host_stop_self_test_only_at_a_tip_that_holds_it",
        ),
        &[(&unheld, &base), (&sibling_head, &sibling), (&head, &held)],
        &[(&head, &[Check::HostStop])],
    );
}

#[test]
fn a_change_to_the_start_helper_alone_runs_the_links_and_the_host_stop_cases() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, base) = fixture("host-stop-helper");
    let helper =
        repository.commit(&[("crates/kestrike-tools/tests/restart/run.rs", "fn t() {}\n")]);
    let beside =
        repository.commit(&[("crates/kestrike-tools/tests/restarts/run.rs", "fn t() {}\n")]);
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "a_change_to_the_start_helper_alone_runs_the_links_and_the_host_stop_cases",
        ),
        &[(&helper, &base), (&beside, &helper)],
        &[(
            &helper,
            &[
                Check::LinksSelfTest,
                Check::Judges,
                Check::HostStop,
                Check::TlaCheck,
            ],
        )],
    );
}

/// A change to an input of the game-day judge's self-test that the host stop self-test does not read runs
/// the game-day self-test only at a tip that holds it.
#[test]
fn a_game_day_judge_input_runs_its_self_test_only_at_a_tip_that_holds_it() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, base) = fixture("gameday");
    let input = "scripts/fis-profiles.json";
    let unheld = repository.commit(&[(input, "{}\n")]);
    let held = repository.commit(&[("crates/kestrike-tools/tests/gameday_judge.rs", "")]);
    let head = repository.commit(&[(input, "{\"x\": 1}\n")]);
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "a_game_day_judge_input_runs_its_self_test_only_at_a_tip_that_holds_it",
        ),
        &[(&unheld, &base), (&head, &held)],
        &[(&head, &[Check::Gameday])],
    );
}

/// A changed path that ends in a carriage return after `.rs` is no Rust path, so an ignore attribute it
/// gains selects nothing, where the same edit to the path without the carriage return selects the
/// selection checks.
#[test]
fn an_ignore_added_to_a_path_ending_in_a_carriage_return_runs_no_check() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, base) = fixture("carriage-return");
    let ignored = "#[ignore = \"slow\"]\nfn t() {}\n";
    let returned = repository.commit(&[("crates/a.rs\r", ignored)]);
    repository.git(&["checkout", "-q", "--detach", &base]);
    let plain = repository.commit(&[("crates/a.rs", ignored)]);
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "an_ignore_added_to_a_path_ending_in_a_carriage_return_runs_no_check",
        ),
        &[(&returned, &base), (&plain, &base)],
        &[(&plain, &SELECTION)],
    );
}

/// A Rust file that holds a byte outside UTF-8 is read with the byte replaced, so an ignore attribute it
/// gains selects the selection checks.
/// In the `ignore` reason, 0xFF and 0xFE both decode to U+FFFD, so the commit that swaps one for the
/// other leaves the span unchanged and selects nothing.
#[test]
fn an_ignore_added_to_a_file_outside_utf8_runs_selection_checks() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, base) = fixture("outside-utf8");
    let path = "crates/raw.rs";
    let write = |text: &[u8]| {
        std::fs::write(repository.top.join(path), text).expect("the file is written");
        repository.git(&["add", "--", path]);
        repository.commit(&[])
    };
    let before = write(b"// \xff\nfn t() {}\n");
    let after = write(b"// \xff\n#[ignore = \"\xff\"]\nfn t() {}\n");
    let swapped = write(b"// \xff\n#[ignore = \"\xfe\"]\nfn t() {}\n");
    let replaced = write("// \u{fffd}\n#[ignore = \"\u{fffd}\"]\nfn t() {}\n".as_bytes());
    let emptied = write(b"// \xff\n#[ignore = \"\"]\nfn t() {}\n");
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "an_ignore_added_to_a_file_outside_utf8_runs_selection_checks",
        ),
        &[
            (&before, &base),
            (&after, &before),
            (&swapped, &after),
            (&replaced, &swapped),
            (&emptied, &swapped),
        ],
        &[(&after, &SELECTION), (&emptied, &SELECTION)],
    );
}

/// A chaos change at a tip that holds the receipt replay runs it after the contract check; a tip cut
/// before the replay runs the contract check alone.
#[test]
fn a_chaos_change_at_a_tip_that_holds_the_receipt_replay_runs_it() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, _) = fixture("replay");
    let base = repository.commit(&[
        ("chaos/survey.md", "s\n"),
        ("scripts/tool.sh", super::chaos_checks::TOOL),
    ]);
    let before = repository.commit(&[("chaos/survey.md", "s\n\n")]);
    let held = repository.commit(&[
        ("chaos/ledger.json", "r\n"),
        ("chaos/project.yaml", super::chaos_checks::PROJECT),
    ]);
    let head = repository.commit(&[("chaos/survey.md", "s\n\n\n")]);
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "a_chaos_change_at_a_tip_that_holds_the_receipt_replay_runs_it",
        ),
        &[(&before, &base), (&head, &held)],
        &[
            (&before, &[Check::Contract]),
            (&head, &[Check::Contract, Check::Replay]),
        ],
    );
}

/// A tip on two lines whose ranges select disjoint checks gets both sets, in run order, in either line
/// order.
#[test]
fn one_commit_pushed_to_two_refs_runs_the_union_of_their_disjoint_checks() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, base) = fixture("disjoint-union");
    let inventory = repository.commit(&[("scripts/test-inventory.json", r#"{"rows": []}"#)]);
    let head = repository.commit(&[("crates/v.rs", "edited\n")]);
    repository.git(&["checkout", "-q", "--detach", &base]);
    let verus = repository.commit(&[("crates/v.rs", "edited\n")]);
    let union = [Check::SelectTests, Check::Admit, Check::Reconcile];
    let test = id(
        module_path!(),
        "one_commit_pushed_to_two_refs_runs_the_union_of_their_disjoint_checks",
    );
    for lines in [
        [(head.as_str(), inventory.as_str()), (&head, &verus)],
        [(&head, &verus), (&head, &inventory)],
    ] {
        assert_plan(&repository, &test, &lines, &[(&head, &union)]);
    }
}

/// A links registry that is not JSON runs the links check at a tip with no comparison base, and the
/// links check on any change of a line with one.
#[test]
fn an_unreadable_links_registry_runs_the_links_check() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, _) = fixture("unreadable-links");
    let broken = repository.commit(&[("verification/models/links.json", "not json")]);
    let head = repository.commit(&[("crates/plain.rs", "edited\n")]);
    repository.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| repository.git(args));
    let every = [
        Check::SelectTests,
        Check::Admit,
        Check::Reconcile,
        Check::Links,
    ];
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "an_unreadable_links_registry_runs_the_links_check",
        ),
        &[(&head, &broken), (&broken, ZERO)],
        &[(&head, &[Check::Links]), (&broken, &every)],
    );
}

/// With no comparison base, `Links` follows the registry or the links tool at the tip and
/// `LinksSelfTest` follows the links tool's test module. The fixture's base selects only `SelectTests`,
/// `Admit` and `Reconcile`.
#[test]
fn a_new_branch_without_origin_main_runs_each_links_row_by_the_file_its_tip_holds() {
    if child().is_some() {
        return plan_row();
    }
    let (repository, base) = fixture("no-base-links");
    let cases = ("crates/kestrike-tools/tests/model_links/mod.rs", "");
    let tool = repository.commit(&[("crates/kestrike-tools/src/tools/model_links/mod.rs", "")]);
    repository.git(&["checkout", "-q", "--detach", &base]);
    let tested = repository.commit(&[cases]);
    repository.git(&["checkout", "-q", "--detach", &base]);
    let registry = links(&repository);
    let both = repository.commit(&[cases]);
    repository.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| repository.git(args));
    let every = [Check::SelectTests, Check::Admit, Check::Reconcile];
    let with = |more: &[Check]| every.iter().chain(more).copied().collect::<Vec<_>>();
    let (linked, unit) = (with(&[Check::Links]), with(&[Check::LinksSelfTest]));
    let full = with(&[Check::Links, Check::LinksSelfTest]);
    assert_plan(
        &repository,
        &id(
            module_path!(),
            "a_new_branch_without_origin_main_runs_each_links_row_by_the_file_its_tip_holds",
        ),
        &[
            (&base, ZERO),
            (&tool, ZERO),
            (&tested, ZERO),
            (&registry, ZERO),
            (&both, ZERO),
        ],
        &[
            (&base, &every),
            (&tool, &linked),
            (&tested, &unit),
            (&registry, &linked),
            (&both, &full),
        ],
    );
}
