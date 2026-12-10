//! A reply of Git that has another form than the read takes, or a Git child that fails, refuses
//! the range. Each row puts a stand-in in the place of `git` for one command of the read.

use super::history::{granted, judged, read_in, row, stood_in, stood_in_behind};
use crate::scan_research_artifacts::Repo;

const NEW: &str = "scripts/new.py";

/// `rowed` makes a repository whose head adds [`NEW`] with its row file at the file's count, so
/// the read of its one commit lists the entries, counts the lines and reads the two blobs.
fn rowed(name: &str) -> (Repo, String, String) {
    let repo = granted(name);
    let base = repo.git(&["rev-parse", "HEAD"]);
    let head = repo.commit(&[(NEW, "a = 1\nb = 2\n"), (row(NEW).as_str(), "2\n")]);
    let read = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!((read.commits, read.files, read.faults.len()), (1, 1, 0));
    (repo, base, head)
}

#[test]
fn a_listing_of_entries_of_another_form_is_refused() {
    let (repo, base, head) = rowed("raw");
    let id = "1".repeat(40);
    let zero = "0".repeat(40);
    let added = format!(":000000 100644 {zero} {id} A\0{NEW}\0");
    for reply in [
        added.trim_end_matches('\0').to_owned(),
        format!("{added}{added}"),
        format!(":000000 100644 {zero} {id} A\0"),
        format!(":000000 100644 {zero} {id} A\0\0"),
        format!(":100644 100644 {id} {id} R100\0scripts/a.py\0{NEW}\0"),
        format!(":100644 100644 {id} {id} X\0{NEW}\0"),
        format!("000000 100644 {zero} {id} A\0{NEW}\0"),
        format!(":000000 100644 {zero} {} A\0{NEW}\0", &id[..12]),
        format!(":000000 10064 {zero} {id} A\0{NEW}\0"),
        format!(":000000 100644 {zero} {id}\0{NEW}\0"),
        format!(":000000 100644 {zero} {id} A \0{NEW}\0"),
        format!("{added}\n"),
    ] {
        let environ = stood_in(&repo, "--raw", reply.as_bytes(), "", 0);
        assert_eq!(
            read_in(&environ, &base, &head),
            Err(format!(
                "git diff-tree --raw {base} {head}: a record has another form"
            )),
            "{reply:?}"
        );
    }
}

#[test]
fn a_count_of_lines_of_another_form_is_refused() {
    let (repo, base, head) = rowed("numstat");
    for reply in [
        String::new(),
        format!("2\t0\t{NEW}"),
        format!("2\t0\t{NEW}\0002\t0\t{NEW}\0"),
        format!("2\t0\t{}\0", row(NEW)),
        format!("-\t0\t{NEW}\0"),
        format!("2\t-\t{NEW}\0"),
        format!("+2\t0\t{NEW}\0"),
        format!("2 \t0\t{NEW}\0"),
        format!("\t0\t{NEW}\0"),
        format!("18446744073709551616\t0\t{NEW}\0"),
        "2\t0\t\0".to_owned(),
        "2\t0\0".to_owned(),
        format!("2 0 {NEW}\0"),
    ] {
        let environ = stood_in(&repo, "--numstat", reply.as_bytes(), "", 0);
        assert_eq!(
            read_in(&environ, &base, &head),
            Err(format!(
                "git diff-tree --numstat {base} {head}: a record has another form"
            )),
            "{reply:?}"
        );
    }
}

#[test]
fn a_first_parent_listing_or_a_commit_s_name_of_another_form_is_refused() {
    let (repo, base, head) = rowed("line");
    let other = "1".repeat(40);
    for reply in [
        format!("{other} {base}\n"),
        format!("{head} {}\n", &base[..12]),
        format!("{head} {base} x\n"),
        format!("{head}  {base}\n"),
        format!("{head} {other}\n{base}\n"),
        format!("{head} {base}\n{base}"),
        format!("{head} {base}\r\n{base}\r\n"),
        format!("{head} {base}\n{base}\nx\n"),
        format!("{head} {base}\n{base} {other}\n{base}\n"),
        format!("{head} {base}\n{base}\n"),
        format!("{head} {other}\n{other} {base}\n{base} {other}\n"),
    ] {
        let environ = stood_in(&repo, "rev-list", reply.as_bytes(), "", 0);
        assert_eq!(
            read_in(&environ, &base, &head),
            Err(format!(
                "git rev-list --first-parent --parents {head} ^{base}: a line has another form"
            )),
            "{reply:?}"
        );
    }
    for reply in [
        String::new(),
        format!("{head}\n"),
        format!("{head} {other}\n"),
        format!("{head} {other}\n{other}\n"),
    ] {
        let environ = stood_in(&repo, "rev-list", reply.as_bytes(), "", 0);
        assert_eq!(
            read_in(&environ, &base, &head),
            Err(format!(
                "the base {base} is not on the first-parent line of the head {head}"
            )),
            "a listing that ends ahead of the base: {reply:?}"
        );
    }
    for reply in [
        String::new(),
        head.clone(),
        format!("{head}\n{head}\n"),
        format!("{}\n", &head[..12]),
        format!("{}\n", head.to_uppercase()),
        format!(" {head}\n"),
    ] {
        let environ = stood_in(&repo, "rev-parse", reply.as_bytes(), "", 0);
        assert_eq!(
            read_in(&environ, "main~1", "main"),
            Err("--base 'main~1' names no single commit".to_owned()),
            "{reply:?}"
        );
    }
}

#[test]
fn a_head_that_is_the_base_holds_no_commit_and_starts_no_listing() {
    let (repo, base, head) = rowed("same");
    let environ = stood_in(&repo, "rev-list", b"", "fatal: no\n", 3);
    let read = read_in(&environ, &head, &head).expect("the range has a verdict");
    assert_eq!((read.commits, read.files, read.faults.len()), (0, 0, 0));
    assert_eq!(
        read_in(&environ, &base, &head),
        Err(format!(
            "git rev-list --first-parent --parents {head} ^{base} --: fatal: no"
        )),
        "the same stand-in refuses a range of one commit, which starts the listing"
    );
}

#[test]
fn a_blob_git_does_not_read_and_a_git_child_that_fails_are_refused() {
    let (repo, base, head) = rowed("blobs");
    let ids = [
        repo.git(&["rev-parse", &format!("{head}:{}", row(NEW))]),
        repo.git(&["rev-parse", &format!("{head}:{NEW}")]),
    ];
    let missing = format!("{} missing\n{} missing\n", ids[0], ids[1]);
    let tree = format!("{} tree 0\n\n{} blob 0\n\n", ids[0], ids[1]);
    for reply in [missing, tree] {
        let environ = stood_in_behind(&repo, "cat-file", reply.as_bytes(), "", 0, true);
        assert_eq!(
            read_in(&environ, &base, &head),
            Err(format!(
                "git cat-file --batch: {} or {} is no blob Git reads",
                ids[0], ids[1]
            )),
            "{reply:?}"
        );
        let environ = stood_in(&repo, "cat-file", reply.as_bytes(), "", 0);
        let refusal = read_in(&environ, &base, &head).expect_err("the reply is refused");
        assert!(
            refusal.starts_with("git cat-file --batch: the ") && !refusal.contains(&ids[0]),
            "the read of the base's exceptions file is the first to take the reply: {refusal}"
        );
    }
    let compared = "diff-tree -r -z --no-renames --no-relative --ignore-submodules=none";
    for (word, command) in [
        (
            "rev-parse",
            format!("rev-parse --verify --end-of-options {base}^{{commit}}"),
        ),
        (
            "rev-list",
            format!("rev-list --first-parent --parents {head} ^{base} --"),
        ),
        (
            "--raw",
            format!("{compared} --raw --no-abbrev {base} {head} --"),
        ),
        (
            "--numstat",
            format!(
                "{compared} --numstat --no-textconv --no-ext-diff --diff-algorithm=myers {base} \
                 {head} --"
            ),
        ),
        ("cat-file", "cat-file --batch".to_owned()),
    ] {
        let environ = stood_in(&repo, word, b"", "fatal: no\nobject\n", 3);
        assert_eq!(
            read_in(&environ, &base, &head),
            Err(format!("git {command}: fatal: no\nobject")),
            "{word}: the refusal names every word of the command"
        );
    }
}

/// The read of a changed path outside the `.py` files asks Git for that path's blobs in a child
/// of its own. The base holds no exceptions file, so the first `cat-file` child reads the first
/// path, and the stand-in answers the second child that the blob both paths share is missing.
#[test]
fn a_changed_file_s_blob_git_does_not_give_is_refused_and_each_path_is_read_by_its_own_child() {
    let repo = Repo::new("rest");
    let base = repo.git(&["rev-parse", "HEAD"]);
    let head = repo.commit(&[
        ("tools/one", "#!/usr/bin/env ruby\n"),
        ("tools/two", "#!/usr/bin/env ruby\n"),
    ]);
    let read = judged(&repo, &base, &head).expect("the range has a verdict");
    assert_eq!((read.commits, read.faults.len()), (1, 0));
    let id = repo.git(&["rev-parse", &format!("{head}:tools/one")]);
    let refusal = Err("git cat-file --batch: a changed entry is no blob Git reads".to_owned());
    for reply in [format!("{id} missing\n"), format!("{id} tree 0\n\n")] {
        let environ = stood_in(&repo, "cat-file", reply.as_bytes(), "", 0);
        assert_eq!(read_in(&environ, &base, &head), refusal, "{reply:?}");
        let environ = stood_in_behind(&repo, "cat-file", reply.as_bytes(), "", 0, true);
        assert_eq!(
            read_in(&environ, &base, &head),
            refusal,
            "the second path's blob is asked of a second child: {reply:?}"
        );
    }
    let blob = format!("{id} blob 20\n#!/usr/bin/env ruby\n\n");
    let environ = stood_in(&repo, "cat-file", blob.as_bytes(), "", 0);
    assert_eq!(
        read_in(&environ, &base, &head).map(|read| read.faults.len()),
        Ok(0),
        "a reply of one blob answers each child, which asks for one path's blob"
    );
}
