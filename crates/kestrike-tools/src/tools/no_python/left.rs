//! [`LEFT`] is the port list: each line of the tree that starts a Python interpreter, with its
//! file, as the line stands there. The rule fails a tree that holds a starting line outside the
//! list and a tree that lacks a line of it, so a commit that ports a line removes its row here.
//! An entry reads this file's text from the tree it judges, by the form `listed` of the rule
//! reads: the line that opens the constant, rows of a path and a raw string, and `];`.

/// Each row is a file's path from the top of the tree and one of its lines without the line
/// feed. A line that stands twice in a file has two rows.
pub const LEFT: &[(&str, &str)] = &[
    (
        ".github/workflows/hardware.yml",
        r#"          verdicts=$(python3 - <<'PY'"#,
    ),
    (
        ".github/workflows/hardware.yml",
        r#"          python3 - <<'PY'"#,
    ),
    (
        ".github/workflows/hardware.yml",
        r#"          python3 - <<'PY'"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  python3 - "$EVIDENCE/campaign-control.txt" "$code" <<'EOF' || fail "the wrong-byte control did not audit before it aborted nonzero""#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  reason=$(python3 - "$EVIDENCE/fuzz.json" "$EVIDENCE/$target.txt" "$target" "$seeds" "${runs:-0 0}" 2>&1 <<'EOF'"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  python3 - "$EVIDENCE/report.json" "$GITHUB_STEP_SUMMARY" "$code" <<'PY'"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  python3 - "$EVIDENCE/report.json" "$GITHUB_STEP_SUMMARY" "$code" <<'PY'"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  python3 - "$EVIDENCE" "$GITHUB_STEP_SUMMARY" <<'EOF'"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  python3 - "$1" "$EVIDENCE" "${2:-}" >> "$GITHUB_STEP_SUMMARY" <<'EOF'"#,
    ),
    (
        "verification/genmc/provision.sh",
        r#"python3 - "$prefix" "$recipe" "$GENMC_COMMIT" "$toolchain" "$NIGHTLY" "$llvm_config" "$clang" "$cxx" <<'EOF'"#,
    ),
    ("verification/reach/measure.sh", r#"  python3 -c '"#),
    (
        "verification/reach/measure.sh",
        r#"python3 - "$scratch" "$profiles" "$recovery" "$restarts" "$(IFS=,; echo "${long[*]}")" \"#,
    ),
];
