//! Takeover rows with a scripted errno on the watermark log.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use crate::bind::record_step::{RecordStep, SCRIPT, Script, Scripted};
use crate::failover::restart::tests as restart_tests;
use crate::failover::takeover::Next;
use crate::failover::takeover::tests as takeover_tests;
use crate::storage::store::sim::Shared;
use crate::storage::store::{Client, FileLog};

thread_local! {
    static MARKS: RefCell<Vec<(RecordStep, u64)>> = const { RefCell::new(Vec::new()) };
}

struct ClearScript;

impl Drop for ClearScript {
    fn drop(&mut self) {
        SCRIPT.with(|script| {
            script.borrow_mut().take();
        });
    }
}

fn base_dir() -> PathBuf {
    let base = std::env::var("TMPDIR").unwrap_or_else(|_| "/home/tsw/.tmp".to_owned());
    crate::scratch::own_dir(Path::new(&base), "full-host", 0o700)
}

fn traced<T>(
    store: &Shared,
    outcomes: &[(RecordStep, Scripted)],
    body: impl FnOnce() -> T,
) -> (T, Vec<(RecordStep, u64)>) {
    let _clear = ClearScript;
    MARKS.with(|marks| marks.borrow_mut().clear());
    let watched = store.clone();
    SCRIPT.with(|script| {
        *script.borrow_mut() = Some(Script {
            outcomes: outcomes.to_vec(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                let owner = restart_tests::shard_now(&watched).owner.get();
                MARKS.with(|marks| marks.borrow_mut().push((step, owner)));
            }),
        });
    });
    let result = body();
    let marks = MARKS.with(|marks| std::mem::take(&mut *marks.borrow_mut()));
    (result, marks)
}

fn prepared() -> (Shared, PathBuf) {
    let store = restart_tests::store(takeover_tests::shard_record(), takeover_tests::with_c());
    takeover_tests::fence_owner(&store);
    let path = base_dir().join("watermark");
    (store, path)
}

fn drive(store: &Shared, path: &Path, seed: bool) -> String {
    let mut log = match FileLog::new(path.to_path_buf()) {
        Ok(log) => log,
        Err(error) => return format!("new {error}"),
    };
    if seed && let Err(error) = log.seed() {
        return format!("seed {error}");
    }
    let mut client = match Client::open(store.clone(), log) {
        Ok(client) => client,
        Err(error) => return format!("open {error}"),
    };
    let reservation = takeover_tests::a_holds_c_registered();
    let mut card = takeover_tests::card_after_cas(
        store,
        takeover_tests::c_pair(),
        takeover_tests::c_host(),
        &reservation,
    );
    let taking = takeover_tests::takeover_of(store, takeover_tests::c_host());
    let ran = taking.run(&mut client, &takeover_tests::stored_c(), &mut card);
    let owner = restart_tests::shard_now(store).owner.get();
    let successor = takeover_tests::c_host().get();
    match ran {
        Ok(restarted) => format!(
            "Ok session={} owner={owner} successor={successor} alarm={:?} device={:?}",
            restarted.session().get(),
            client.alarm(),
            card.log
        ),
        Err(refused) => {
            let next = taking.next(&refused);
            format!(
                "Err owner={owner} successor={successor} alarm={:?} next={next:?} refused={refused:?}",
                client.alarm()
            )
        }
    }
}

fn restart_of(next: &Next<'_>, store: &Shared, path: &Path) -> String {
    let Next::Restart(restart) = next else {
        return "stop".to_owned();
    };
    let log = match FileLog::new(path.to_path_buf()) {
        Ok(log) => log,
        Err(error) => return format!("reopen {error}"),
    };
    let mut client = match Client::open(store.clone(), log) {
        Ok(client) => client,
        Err(error) => return format!("reopen-client {error}"),
    };
    let reservation = takeover_tests::a_holds_c_registered();
    let mut card = takeover_tests::Card::new(takeover_tests::c_pair(), &reservation);
    let ran = restart.run(&mut client, &takeover_tests::stored_c(), &mut card);
    let owner = restart_tests::shard_now(store).owner.get();
    match ran {
        Ok(_) => format!(
            "Ok owner={owner} alarm={:?} device={:?}",
            client.alarm(),
            card.log
        ),
        Err(refused) => format!(
            "Err owner={owner} alarm={:?} device={:?} refused={refused:?}",
            client.alarm(),
            card.log
        ),
    }
}

const REPLACE: [RecordStep; 9] = [
    RecordStep::Create,
    RecordStep::Write,
    RecordStep::FileSync,
    RecordStep::Link,
    RecordStep::Exchange,
    RecordStep::Probe,
    RecordStep::Unlink,
    RecordStep::DirectoryOpen,
    RecordStep::DirectorySync,
];

fn passes_then(step: RecordStep, before: usize) -> Vec<(RecordStep, Scripted)> {
    let mut outcomes = vec![(step, Scripted::Pass); before];
    outcomes.extend(std::iter::repeat_n(
        (step, Scripted::Errno(libc::ENOSPC)),
        32,
    ));
    outcomes
}

#[test]
fn a_takeover_log_that_cannot_be_written() {
    let (store, path) = prepared();
    let prior = restart_tests::shard_now(&store).owner.get();
    let successor = takeover_tests::c_host().get();
    let (clean, marks) = traced(&store, &[], || drive(&store, &path, true));
    eprintln!("TAKEOVER clean prior={prior} successor={successor} {clean}");
    for (step, owner) in &marks {
        eprintln!("TAKEOVER mark {step:?} owner={owner}");
    }
    assert!(
        clean.contains(&format!("owner={successor}")),
        "the clean takeover names the successor: {clean}"
    );
    let mut ran = 0;
    for step in REPLACE {
        let before = marks
            .iter()
            .take_while(|(_, owner)| *owner != successor)
            .filter(|(seen, _)| *seen == step)
            .count();
        let after = marks
            .iter()
            .skip_while(|(_, owner)| *owner != successor)
            .any(|(seen, _)| *seen == step);
        if !after {
            eprintln!("TAKEOVER drop {step:?} before={before} the raise never reached it");
            continue;
        }
        ran += 1;
        let (store, path) = prepared();
        let outcomes = passes_then(step, before);
        let (faulted, fault_marks) = traced(&store, &outcomes, || drive(&store, &path, true));
        eprintln!("TAKEOVER row {step:?} before={before} {faulted}");
        let crossed = fault_marks.iter().any(|(_, owner)| *owner == successor);
        eprintln!("TAKEOVER row {step:?} owner_became_successor={crossed}");
        if Some(step)
            == marks
                .iter()
                .find(|(_, owner)| *owner == successor)
                .map(|(step, _)| *step)
        {
            let again = again(&store, &path);
            eprintln!("TAKEOVER again {step:?} {again}");
        }
        let held = fields(&store);
        eprintln!("TAKEOVER record {step:?} {held} crossed={crossed}");
        assert!(faulted.contains("Log"), "{step:?} {faulted}");
    }
    assert!(ran > 0, "no raise step followed the shard write");
}

fn again(store: &Shared, path: &Path) -> String {
    use crate::failover::retire::Target;
    use crate::failover::takeover::{Check, Refused};
    use crate::storage::store::StoreError;
    let refused = Refused {
        check: Check::TakeOver(StoreError::Log),
        recovery: Some(Target::of(&takeover_tests::taken(
            &takeover_tests::shard_record(),
            takeover_tests::c_host(),
        ))),
    };
    let taking = takeover_tests::takeover_of(store, takeover_tests::c_host());
    restart_of(&taking.next(&refused), store, path)
}

fn fields(store: &Shared) -> String {
    use crate::failover::records::ShardRecord;
    use crate::storage::store::Key;
    use crate::storage::store_tests::{client, shard};
    let read = client(store)
        .read::<ShardRecord>(Key::Shard(shard()))
        .expect("the shard record");
    format!(
        "owner={} E={} version={:?}",
        read.value().owner.get(),
        read.value().attempts,
        read.version()
    )
}
