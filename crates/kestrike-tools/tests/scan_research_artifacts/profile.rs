//! The scan admits one profiler's output: the profile that guides the release build, at its one path,
//! under an admission of exactly that path, with the bytes the record beside it states.

use super::Repo;

const PROFILE: &str = "crates/kestrike/profile/aarch64.profdata";
const RECORD: &str = "crates/kestrike/profile/aarch64.json";
const ADMISSIONS: &str = "verification/end-to-end-benchmarks.json";

/// The SHA-256 of the three bytes `abc`, the first vector of FIPS 180-4's examples.
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

const REFUSED: &str =
    "profile-output:crates/kestrike/profile/aarch64.profdata is named as an LLVM profile";
const STALE: &str =
    "stale-admission:crates/kestrike/profile/aarch64.profdata admits no path the scan refuses";

fn admitted(paths: &[&str]) -> String {
    let entries: Vec<String> = paths
        .iter()
        .map(|path| format!("{{\"path\": \"{path}\", \"reason\": \"guides the release build\"}}"))
        .collect();
    format!("{{\"admitted\": [{}]}}\n", entries.join(", "))
}

/// A scan that admitted every profile under an admission, or this path with any bytes, would pass
/// each tree below that the case requires refused.
#[test]
fn the_guiding_profile_passes_at_its_path_with_its_record_s_bytes_and_is_refused_otherwise() {
    let repo = Repo::new("profile");
    let record = format!("{{\"sha256\": \"{ABC}\"}}\n");
    let own = admitted(&[PROFILE]);
    repo.commit(&[(PROFILE, "abc"), (RECORD, &record), (ADMISSIONS, &own)]);
    repo.passes();

    repo.commit(&[(PROFILE, "abd")]);
    repo.refused(&[REFUSED, STALE]);
    repo.commit(&[(PROFILE, "abc")]);
    repo.passes();

    for (record, why) in [
        (
            format!("{{\"sha256\": \"{}\"}}\n", ABC.to_uppercase()),
            "digits in upper case",
        ),
        (
            format!("{{\"sha256\": \"{ABC}\", \"sha256\": \"{ABC}\"}}\n"),
            "a repeated key",
        ),
        (format!("[\"{ABC}\"]\n"), "no object"),
        (format!("{{\"sha256\": \"{ABC}\""), "no JSON"),
    ] {
        repo.commit(&[(RECORD, &record)]);
        let run = repo.scan(&[]);
        assert_eq!(run.code, Some(1), "{why}: {}", run.stderr);
        assert_eq!(
            run.stdout,
            format!("refuses {REFUSED}\nrefuses {STALE}\n"),
            "{why}"
        );
    }
    repo.git(&["rm", "-q", "--", RECORD]);
    repo.git(&["commit", "-q", "-m", "no record"]);
    repo.refused(&[REFUSED, STALE]);
    repo.commit(&[(RECORD, &format!("{{\"sha256\": \"{ABC}\"}}\n"))]);
    repo.passes();

    let second = "crates/kestrike/profile/x86_64.profdata";
    repo.commit(&[(second, "abc"), (ADMISSIONS, &admitted(&[PROFILE, second]))]);
    repo.refused(&[
        "profile-output:crates/kestrike/profile/x86_64.profdata is named as an LLVM profile",
        "stale-admission:crates/kestrike/profile/x86_64.profdata admits no path the scan refuses",
    ]);
    repo.git(&["rm", "-q", "--", second]);
    repo.commit(&[(ADMISSIONS, &admitted(&["crates/kestrike/profile/"]))]);
    repo.refused(&[
        REFUSED,
        "stale-admission:crates/kestrike/profile/ admits no path the scan refuses",
    ]);
    repo.git(&["rm", "-q", "--", ADMISSIONS]);
    repo.git(&["commit", "-q", "-m", "no admission"]);
    repo.refused(&[REFUSED]);
}
