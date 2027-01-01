//! The cases of the page exchange: a word's request taken once and its answer read back, two requests at
//! once, the requests the owner's side removes with no answer, what its start removes, a word that no owner
//! answers, a directory of another mode, a start over a held state directory that was renamed away, and a
//! state directory that carries the set-group-ID bit.
//! Each case stands in a state directory of its own. A word's
//! clock is the case's, and the case plays the other side inside the word's pause, between two of its
//! looks, so no case waits on a thread or on real time.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::super::super::fixture::temp_base;
use super::super::super::held_directory::HeldDirectory;
use super::{
    DIRECTORY_NAME, Edge, Exchange, Request, Unanswered, Withdrawn, asked, private_directory,
};

/// A reading's three lines, as an answer holds them.
const PAGE: &str = "{\"page\":\"open\",\"asked_us\":1,\"returned_us\":2,\"sequence\":1}\n{\"page_read_latency\":[]}\n{\"page_write_latency\":[]}\n";

/// A private directory of the case's own, which stands for a state directory.
fn state(tag: &str) -> PathBuf {
    crate::scratch::own_dir(&temp_base(), tag, 0o700)
}

/// The state directory at `state`, held, as an owner's start is handed the one its lock holds.
fn held(state: &Path) -> HeldDirectory {
    HeldDirectory::open(state).expect("the state directory is held")
}

/// The names of the entries of `dir`, sorted.
fn names(dir: &Path) -> Vec<String> {
    let entries = fs::read_dir(dir).expect("the directory's listing");
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Writes `text` as the entry `name` of `dir` at `mode`, by the standard library's calls and with no code
/// of the exchange.
fn by_hand(dir: &Path, name: &str, text: &str, mode: u32) {
    let path = dir.join(name);
    fs::write(&path, text).expect("the file's bytes");
    fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("the file's mode");
}

/// The five lines of a request of `run` at the edge `at` under `id`, whose deadline is `deadline_us`,
/// written out as the module's text states the form.
fn form(id: &str, run: &str, at: &str, deadline_us: u64) -> String {
    format!("form 1\nid {id}\nrun {run}\nat {at}\ndeadline_us {deadline_us}\n")
}

/// A word places one request, of the five lines of its form, at mode 0600 and under the `ID` of its
/// deadline, five seconds ahead of its clock, and of its process; the owner's side takes it once, by a
/// read and an unlink, and the word returns the bytes of the answer the owner's side placed, an entry of
/// mode 0600 until the word reads it. Behind the word the directory, of mode 0700, holds neither file.
/// The case reads each file's final bytes and its mode and sees no step of a write: that a file is
/// installed whole, by one rename of a staged file of mode 0600, is the private record writer's property,
/// which `a_private_write_holds_its_unnamed_staged_file_at_mode_0600_at_its_first_byte` of the mappings'
/// cases and `a_write_with_no_file_read_reaches_no_exchange_and_takes_the_steps_it_took` of the record
/// exchange's cases hold. A word that left its request, an owner's side that handed a request on twice,
/// and a word that returned other bytes than the answer's would each fail here.
#[test]
fn a_word_s_request_is_taken_once_and_its_answer_comes_back_whole() {
    let state = state("page-exchange");
    let owner = Exchange::begin(&held(&state)).expect("the owner's side begins");
    let exchange = state.join(DIRECTORY_NAME);
    let mode = |path: &Path| fs::metadata(path).expect("an entry").mode() & 0o7777;
    assert_eq!(mode(&exchange), 0o700);
    let id = format!("45000000-{}", std::process::id());
    let (asking, answer) = (format!("request-{id}"), format!("answer-{id}"));
    let taken = RefCell::new(Vec::new());
    let serve = |look: Duration| {
        assert_eq!(look, Duration::from_millis(10));
        if taken.borrow().is_empty() {
            let placed = fs::read_to_string(exchange.join(&asking)).expect("the request");
            assert_eq!(placed, form(&id, "span-1", "open", 45_000_000));
            assert_eq!(
                (mode(&exchange.join(&asking)), names(&exchange)),
                (0o600, vec![asking.clone()])
            );
            taken.borrow_mut().extend(owner.take());
            assert_eq!(owner.take(), None, "a request is taken once");
            owner.answer(&id, PAGE).expect("the answer is placed");
            let placed = (mode(&exchange.join(&answer)), names(&exchange));
            assert_eq!(placed, (0o600, vec![answer.clone()]));
        }
    };
    let answered = asked(&state, ("span-1", Edge::Open), || Some(40_000_000), serve);
    assert_eq!(answered.expect("an answer"), PAGE.as_bytes());
    let request = Request {
        id,
        run: "span-1".to_owned(),
        edge: Edge::Open,
        deadline_us: 45_000_000,
    };
    assert_eq!(taken.take(), [request]);
    assert_eq!(names(&exchange), Vec::<String>::new());
    fs::remove_dir_all(state).expect("the case's directory is removed");
}

/// Two requests that stand at once are handed on one at a time, the earlier deadline first, and each
/// answer stands under its own request's `ID`: the word reads its own lines and leaves the other's. The
/// word's request, of the deadline 100,000,000, is created first, and the request of the deadline
/// 99,999,999 is placed by hand behind it, inside the word's first pause: the later deadline stands first
/// in the order of creation and, with its nine digits against eight, first in the order of the names'
/// text. An owner's side that took requests in the listing's order or in the order of their names, or a
/// word that read any answer it found, would fail here.
#[test]
fn two_requests_at_once_are_handed_on_by_their_deadlines_and_each_gets_its_own_answer() {
    let state = state("page-two");
    let owner = Exchange::begin(&held(&state)).expect("the owner's side begins");
    let exchange = state.join(DIRECTORY_NAME);
    let order = RefCell::new(Vec::new());
    let serve = |_: Duration| {
        if order.borrow().is_empty() {
            let own = format!("request-100000000-{}", std::process::id());
            assert_eq!(names(&exchange), [own], "the word's request stands first");
            by_hand(
                &exchange,
                "request-99999999-7",
                &form("99999999-7", "span-2", "close", 99_999_999),
                0o600,
            );
        }
        while let Some(request) = owner.take() {
            let lines = format!("{{\"answers\":\"{}\"}}\n", request.run);
            owner
                .answer(&request.id, &lines)
                .expect("the answer is placed");
            order
                .borrow_mut()
                .push((request.run, request.edge, request.deadline_us));
        }
    };
    let answered = asked(&state, ("span-1", Edge::Open), || Some(95_000_000), serve);
    assert_eq!(answered.expect("an answer"), b"{\"answers\":\"span-1\"}\n");
    let handed = [
        ("span-2".to_owned(), Edge::Close, 99_999_999),
        ("span-1".to_owned(), Edge::Open, 100_000_000),
    ];
    assert_eq!(order.take(), handed);
    assert_eq!(names(&exchange), ["answer-99999999-7"]);
    let other = fs::read_to_string(exchange.join("answer-99999999-7")).expect("the other answer");
    assert_eq!(other, "{\"answers\":\"span-2\"}\n");
    fs::remove_dir_all(state).expect("the case's directory is removed");
}

/// A request that is cut, of another form, under another name than its `id`, of another deadline than its
/// `ID` states, of a run or an edge outside the form, longer than its bound, of another mode than 0600 or
/// under a name that states no deadline is removed by the look that reads it and handed to nobody; the one
/// whole request, of the latest deadline, is the look's, and an entry under a staging name stands as it
/// stood. An owner's side that read a request's members and not its whole text would hand one of them on.
#[test]
fn a_request_that_is_cut_of_another_form_or_under_another_name_is_removed_and_never_handed_on() {
    let state = state("page-unread");
    let owner = Exchange::begin(&held(&state)).expect("the owner's side begins");
    let exchange = state.join(DIRECTORY_NAME);
    let whole = |id: &str| form(id, "span-1", "open", 45_000_000);
    let long = format!("{}{}", whole("45000000-18"), " ".repeat(200));
    let rows: [(&str, &str, String, u32); 10] = [
        (
            "cut behind its third line",
            "request-45000000-10",
            "form 1\nid 45000000-10\nrun span-1\n".to_owned(),
            0o600,
        ),
        (
            "cut ahead of its last line feed",
            "request-45000000-11",
            whole("45000000-11").trim_end().to_owned(),
            0o600,
        ),
        (
            "of another form",
            "request-45000000-12",
            whole("45000000-12").replace("form 1", "form 2"),
            0o600,
        ),
        (
            "under another name than its id",
            "request-45000000-13",
            whole("45000000-14"),
            0o600,
        ),
        (
            "of another deadline than its id states",
            "request-45000000-15",
            form("45000000-15", "span-1", "open", 46_000_000),
            0o600,
        ),
        (
            "of a run outside the form",
            "request-45000000-16",
            form("45000000-16", "Span", "open", 45_000_000),
            0o600,
        ),
        (
            "of an edge outside the form",
            "request-45000000-17",
            form("45000000-17", "span-1", "between", 45_000_000),
            0o600,
        ),
        ("longer than its bound", "request-45000000-18", long, 0o600),
        (
            "of a mode that others read",
            "request-45000000-19",
            whole("45000000-19"),
            0o644,
        ),
        (
            "under a name that states no deadline",
            "request-later",
            whole("later"),
            0o600,
        ),
    ];
    for (_, name, text, mode) in &rows {
        by_hand(&exchange, name, text, *mode);
    }
    by_hand(&exchange, "request-45000000-20.tmp", "form 1\n", 0o600);
    by_hand(
        &exchange,
        "request-47000000-30",
        &form("47000000-30", "span-9", "close", 47_000_000),
        0o600,
    );
    let handed = owner.take().expect("the whole request");
    assert_eq!(
        (handed.id.as_str(), handed.run.as_str(), handed.edge),
        ("47000000-30", "span-9", Edge::Close)
    );
    assert_eq!(names(&exchange), ["request-45000000-20.tmp"]);
    // Each row alone is removed and handed to nobody.
    for (row, name, text, mode) in &rows {
        by_hand(&exchange, name, text, *mode);
        assert_eq!(owner.take(), None, "a request {row}");
        assert_eq!(
            names(&exchange),
            ["request-45000000-20.tmp"],
            "a request {row}"
        );
    }
    fs::remove_dir_all(state).expect("the case's directory is removed");
}

/// The owner's side makes the directory where none stands, at mode 0700, and removes at its start every
/// request and answer that stands in it, staging entries of either among them, and no other entry. A
/// directory that others can read, and a file under the directory's name, refuse both sides with every
/// entry left; a word reads a state directory with no exchange directory as one no owner has served. A
/// start that kept an earlier incarnation's request would answer it under a later driver's numbers.
#[test]
fn the_owner_s_side_removes_what_stood_at_its_start_and_a_directory_of_another_mode_refuses_both_sides()
 {
    let state = state("page-start");
    let silent = || asked(&state, ("span-1", Edge::Open), || Some(1), |_| ());
    assert!(matches!(silent(), Err(Unanswered::Absent)), "no directory");
    drop(Exchange::begin(&held(&state)).expect("the owner's side begins"));
    let exchange = state.join(DIRECTORY_NAME);
    let stood = [
        "answer-1-1",
        "answer-2-2.tmp",
        "kept",
        "request-1-1",
        "request-2-2.tmp",
    ];
    for name in stood {
        by_hand(&exchange, name, "left by an earlier incarnation\n", 0o600);
    }
    let shared = |mode: u32| fs::set_permissions(&exchange, fs::Permissions::from_mode(mode));
    for mode in [0o755, 0o750, 0o500] {
        shared(mode).expect("the directory's mode");
        let begun = Exchange::begin(&held(&state))
            .map(drop)
            .map_err(|error| error.kind());
        assert_eq!(begun, Err(io::ErrorKind::PermissionDenied), "{mode:o}");
        let refused = |error: &io::Error| error.kind() == io::ErrorKind::PermissionDenied;
        assert!(
            matches!(silent(), Err(Unanswered::Refused(error)) if refused(&error)),
            "{mode:o}"
        );
    }
    shared(0o700).expect("the directory's mode");
    assert_eq!(names(&exchange), stood);
    drop(Exchange::begin(&held(&state)).expect("the owner's side begins"));
    assert_eq!(names(&exchange), ["kept"]);
    fs::remove_dir_all(&exchange).expect("the directory's removal");
    by_hand(
        &state,
        DIRECTORY_NAME,
        "a file under the directory's name\n",
        0o600,
    );
    assert!(
        Exchange::begin(&held(&state)).is_err(),
        "a file under the name"
    );
    assert!(
        matches!(silent(), Err(Unanswered::Refused(_))),
        "a file under the name"
    );
    fs::remove_dir_all(state).expect("the case's directory is removed");
}

/// A word that no owner answers looks each 10 ms until its clock reads more than two seconds behind its
/// deadline, returns no answer and withdraws its request, and says what the withdrawal saw of it: that the
/// request still stood, where no owner's side read the directory; that it was gone, where an owner's side
/// took it and answered nothing; and the unlink's error, where the entry under the request's name is a
/// directory that the case put there. A clock that gives no reading at a look ends the wait there, with an
/// outcome of its own and after no pause, and is no wait that ran to its end. A clock that gives no
/// reading for the deadline and a run of another form place nothing. A word that returned an answer it did
/// not read, left its request for a later owner, read a clock with no reading as a wait that passed, or
/// said that an owner took a request whose withdrawal failed, would fail here.
#[test]
fn a_word_that_no_owner_answers_withdraws_its_request_and_says_what_the_withdrawal_saw() {
    let state = state("page-silent");
    let owner = Exchange::begin(&held(&state)).expect("the owner's side begins");
    let exchange = state.join(DIRECTORY_NAME);
    // Each read of the clock stands one second behind the read before it: the deadline is 45,000,000, and
    // the read at 48,000,000 is the first more than two seconds behind it.
    let stepped = || {
        let now_us = Cell::new(39_000_000);
        move || Some(now_us.replace(now_us.get() + 1_000_000) + 1_000_000)
    };
    let looks = Cell::new(0);
    let own = format!("request-45000000-{}", std::process::id());
    let counted = |look: Duration| {
        assert_eq!(look, Duration::from_millis(10));
        assert_eq!(names(&exchange), std::slice::from_ref(&own));
        looks.set(looks.get() + 1);
    };
    let unserved = asked(&state, ("span-1", Edge::Open), stepped(), counted);
    assert!(
        matches!(unserved, Err(Unanswered::Silent(Withdrawn::Stood))),
        "{unserved:?}"
    );
    assert_eq!((looks.get(), names(&exchange)), (7, Vec::new()));
    let took = |_: Duration| drop(owner.take());
    let unanswered = asked(&state, ("span-1", Edge::Close), stepped(), took);
    assert!(
        matches!(unanswered, Err(Unanswered::Silent(Withdrawn::Gone))),
        "{unanswered:?}"
    );
    // The case removes the request and makes a directory under its name, which no unlink removes.
    let exchanged = |_: Duration| {
        if exchange.join(&own).is_file() {
            fs::remove_file(exchange.join(&own)).expect("the request's removal");
            fs::create_dir(exchange.join(&own)).expect("a directory under the request's name");
        }
    };
    let unwithdrawn = asked(&state, ("span-1", Edge::Open), stepped(), exchanged);
    let kept = |error: &io::Error| error.raw_os_error() == Some(libc::EISDIR);
    assert!(
        matches!(&unwithdrawn, Err(Unanswered::Silent(Withdrawn::Failed(error))) if kept(error)),
        "{unwithdrawn:?}"
    );
    fs::remove_dir(exchange.join(&own)).expect("the directory's removal");
    // A clock that reads once, for the deadline, and gives no reading at the first look.
    let reads = Cell::new(0);
    let blind = || (reads.replace(reads.get() + 1) == 0).then_some(40_000_000);
    let unpaused = |_: Duration| panic!("a wait that the clock ended pauses");
    let unread = asked(&state, ("span-1", Edge::Open), blind, unpaused);
    assert!(
        matches!(unread, Err(Unanswered::Unread(Withdrawn::Stood))),
        "{unread:?}"
    );
    assert_eq!((reads.get(), names(&exchange)), (2, Vec::new()));
    let unread = asked(&state, ("span-1", Edge::Open), || None, |_| ());
    assert!(matches!(unread, Err(Unanswered::Refused(_))), "{unread:?}");
    let named = |error: &io::Error| error.kind() == io::ErrorKind::InvalidInput;
    for run in ["", "Span", "span_1", &"s".repeat(65)] {
        let refused = asked(&state, (run, Edge::Open), || Some(1), |_| ());
        assert!(
            matches!(&refused, Err(Unanswered::Refused(error)) if named(error)),
            "{run:?}: {refused:?}"
        );
    }
    assert_eq!(names(&exchange), Vec::<String>::new());
    fs::remove_dir_all(state).expect("the case's directory is removed");
}

/// The owner's side begins in the directory it is handed, held, and in no directory that stands under that
/// one's path by then. The case holds a state directory whose exchange holds a request and an answer,
/// renames that directory away and makes a second one under the first one's path, whose exchange holds a
/// request and an answer of its own. The start over the held directory removes the first one's two entries,
/// under the name the case gave it, and leaves the second one's two as they stood. A start that looked the
/// state directory's path up again would remove the second one's entries and leave the first one's.
#[test]
fn the_owner_s_side_begins_in_the_directory_it_holds_and_not_in_the_one_under_its_path() {
    let base = state("page-held");
    let (path, moved) = (base.join("state"), base.join("moved"));
    let stand = |state: &Path, stood: [&str; 2]| {
        let exchange = state.join(DIRECTORY_NAME);
        let mut private = fs::DirBuilder::new();
        private.recursive(true).mode(0o700);
        private.create(&exchange).expect("an exchange's directory");
        for name in stood {
            by_hand(&exchange, name, "left by an earlier incarnation\n", 0o600);
        }
        exchange
    };
    stand(&path, ["answer-1-1", "request-1-1"]);
    let first = held(&path);
    fs::rename(&path, &moved).expect("the held directory is renamed away");
    let second = stand(&path, ["answer-2-2", "request-2-2"]);
    let renamed = moved.join(DIRECTORY_NAME);
    assert_eq!(names(&renamed), ["answer-1-1", "request-1-1"]);
    drop(Exchange::begin(&first).expect("the owner's side begins"));
    let left = (names(&second), names(&renamed));
    let wanted = (
        vec!["answer-2-2".to_owned(), "request-2-2".to_owned()],
        Vec::new(),
    );
    assert_eq!(left, wanted, "under the path, and in the held directory");
    fs::remove_dir_all(base).expect("the case's directory is removed");
}

/// Both sides take the exchange of a state directory that carries the set-group-ID bit, which the admission
/// of a state directory does not judge. Under a state directory of mode 02700 the directory that the
/// owner's start makes inherits the bit and reads 02700; the start holds it, and a word placed by the
/// command's side gets the answer the owner's side wrote. The bit opens the directory to no group: at the
/// modes 02750 and 0750 the same directory refuses both sides. The rule is one over a mode and two users:
/// the permission bits 0700 and the state directory's user, whatever bits stand above them, so a directory
/// of another user is refused at each of those modes. The rule is asked by its numbers there, since a
/// caller with no capability over a second user can give no directory away. A hold that judged the bits
/// above the permission bits would refuse the directory its own start made, and one that dropped the
/// group's bits or the user with them would take a directory that a group reads or that another user owns.
#[test]
fn both_sides_take_a_state_directory_of_mode_02700_and_refuse_a_group_s_access_and_another_user() {
    let state = state("page-setgid");
    let mode = |path: &Path| fs::metadata(path).expect("an entry").mode() & 0o7777;
    let set = |path: &Path, mode: u32| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the directory's mode");
    };
    set(&state, 0o2700);
    assert_eq!(mode(&state), 0o2700, "the state directory keeps the bit");
    let owner = Exchange::begin(&held(&state));
    let exchange = state.join(DIRECTORY_NAME);
    assert_eq!(mode(&exchange), 0o2700, "the directory inherits the bit");
    let serve = |_: Duration| {
        let owner = owner.as_ref().expect("the owner's side");
        if let Some(request) = owner.take() {
            owner
                .answer(&request.id, PAGE)
                .expect("the answer is placed");
        }
    };
    let answered = asked(&state, ("span-1", Edge::Open), || Some(40_000_000), serve);
    let taken = (
        owner.as_ref().map(drop).map_err(io::Error::kind),
        answered.map_err(|unanswered| format!("{unanswered:?}")),
    );
    assert_eq!(taken, (Ok(()), Ok(PAGE.as_bytes().to_vec())));
    for shared in [0o2750, 0o750] {
        set(&exchange, shared);
        let begun = Exchange::begin(&held(&state))
            .map(drop)
            .map_err(|error| error.kind());
        assert_eq!(begun, Err(io::ErrorKind::PermissionDenied), "{shared:o}");
        let word = asked(&state, ("span-1", Edge::Open), || Some(1), |_| ());
        let refused = |error: &io::Error| error.kind() == io::ErrorKind::PermissionDenied;
        assert!(
            matches!(&word, Err(Unanswered::Refused(error)) if refused(error)),
            "{shared:o}: {word:?}"
        );
    }
    // The rule by its numbers, over a directory's mode with its file type, its owner and the state
    // directory's user.
    const USER: u32 = 1000;
    for above in [0o040000, 0o042000, 0o041000, 0o044000] {
        assert!(private_directory(above | 0o700, USER, USER), "{above:o}");
        assert!(!private_directory(above | 0o750, USER, USER), "{above:o}");
        assert!(!private_directory(above | 0o701, USER, USER), "{above:o}");
        assert!(!private_directory(above | 0o500, USER, USER), "{above:o}");
        for stranger in [0, USER + 1] {
            assert!(
                !private_directory(above | 0o700, stranger, USER),
                "{above:o} of {stranger}"
            );
        }
    }
    fs::remove_dir_all(state).expect("the case's directory is removed");
}
