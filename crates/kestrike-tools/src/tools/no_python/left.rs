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
        r#"  modules=$(python3 -c 'import json; print(json.dumps(sorted(json.load(open("scripts/test-inventory.json"))["loom"])))')"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  record=$(python3 -c 'import json, sys"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  mapfile -t spec < <(python3 -c 'import json, sys"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  read -r arch features < <(python3 -c 'import json, sys"#,
    ),
    ("scripts/rust-lane.sh", r#"  python3 -c 'import json, sys"#),
    (
        "scripts/rust-lane.sh",
        r#"  install=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["install"])' "$GUEST_ARTIFACT") \"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  [ "$(basename "$NATIVE_RECORD")" = "$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["generated"])' "$GUEST_ARTIFACT")" ] \"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  [ "$NATIVE_ARCHIVES" = "$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["archives"])' "$GUEST_ARTIFACT")" ] \"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  RUSTFLAGS=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["rustflags"])' "$GUEST_ARTIFACT")"#,
    ),
    ("scripts/rust-lane.sh", r#"  executable=$(python3 -c '"#),
    (
        "scripts/rust-lane.sh",
        r#"  python3 -c 'import json, sys; print("\n".join(json.load(open("scripts/test-inventory.json"))[sys.argv[1]][sys.argv[2]]))' "$1" "$2""#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  controls=$(python3 -c 'import json; [print(c["test"], c["diagnostic"], sep="\t") for c in json.load(open("scripts/test-inventory.json"))["miri"]["controls"]]') \"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  seeds=$(python3 -c 'import json; print(json.load(open("scripts/test-inventory.json"))["miri_sweep"]["seeds"])')"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"    fail "the sweep was refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")""#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  [ "$code" -eq 0 ] || fail "the RC11 judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")""#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  [ "$code" -eq 0 ] || fail "the Kani judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")""#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  std=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["genmc_std"]["path"])' "$EVIDENCE/identity.json")"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  toolchain=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["rustc"]["toolchain"])' "$EVIDENCE/identity.json")"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  [ "$code" -eq 0 ] || fail "the GenMC judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")""#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  read -r url digest toolchain version < <(python3 -c 'import json, sys"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  library=$(python3 -c 'import json, sys"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  [ "$verdict" -eq 0 ] || fail "the Verus judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")""#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  read -r java jar < <(python3 -c 'import json, sys; d = json.load(open(sys.argv[1]))"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  python3 -c 'import json, sys; d = json.load(open(sys.argv[1]))"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  python3 -c 'import json, sys; d = json.load(open(sys.argv[1]))"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  workers=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["workers"])' verification/tlc/expected.json)"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  [ "$verdict" -eq 0 ] || fail "the TLC judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")""#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  done < <(python3 -c 'import json, sys; d = json.load(open(sys.argv[1]))"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  python3 -c 'import json, sys; print("apalache-dist-" + json.load(open(sys.argv[1]))["apalache"]["version"])' \"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  python3 -c 'import json, sys; d = json.load(open(sys.argv[1]))"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  [ "$verdict" -eq 0 ] || fail "the Quint judgment refused: $(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["reason"])' "$EVIDENCE/report.json")""#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  workers=$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["workers"])' verification/quint/expected.json)"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  read -r FRAME_SECONDS CAMPAIGN_SECONDS RECORD_SECONDS WIRE_SECONDS < <(python3 -c 'import json, sys"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  exe=$(python3 -c 'import json, sys"#,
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
        r#"  mapfile -t callers < <(python3 -c 'import json,sys; print("\n".join(json.load(open(sys.argv[1]))["callers"]))' \"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  python3 - "$EVIDENCE/report.json" "$GITHUB_STEP_SUMMARY" "$code" <<'PY'"#,
    ),
    (
        "scripts/rust-lane.sh",
        r#"  mapfile -t callers < <(python3 -c 'import json,sys; print("\n".join(json.load(open(sys.argv[1]))["callers"]))' \"#,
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
