use std::os::unix::fs::DirBuilderExt;

use super::*;
use crate::native::hosted_tests::{Counts, Free};

#[derive(Clone, Copy)]
enum Take {
    Nothing,
    Gone(&'static str),
    Text(&'static str, &'static str),
    Driver(&'static str),
    NoConfig,
    /// The function's command register reads this from the environment's stage on.
    Function(u16),
    NoCounts,
    NoKey,
}

type Row = (&'static str, (Stage, Option<Plant>), Take);

const HEALTHY: (Stage, Option<Plant>) = (Stage::Stations, None);
const TAG: &str = "sys/devices/virtual/dmi/id/board_asset_tag";
const BOOT_ID: &str = "proc/sys/kernel/random/boot_id";
const OFF: Take = Take::Function(0x0002);
const ON: Take = Take::Function(0x0006);

fn rows() -> Vec<Row> {
    let short = (Stage::Arena, Some(Plant::ShortMap));
    vec![
        ("the instance's tag gone", HEALTHY, Take::Gone(TAG)),
        (
            "another instance's tag",
            HEALTHY,
            Take::Text(TAG, "i-0fffffffffffffff0\n"),
        ),
        ("the boot ID gone", HEALTHY, Take::Gone(BOOT_ID)),
        (
            "another boot's ID",
            HEALTHY,
            Take::Text(BOOT_ID, OTHER_BOOT),
        ),
        (
            "the mount table gone",
            HEALTHY,
            Take::Gone("proc/thread-self/mountinfo"),
        ),
        ("the function on ena", HEALTHY, Take::Driver("ena")),
        ("the function's config not open", HEALTHY, Take::NoConfig),
        ("no key file", HEALTHY, Take::NoKey),
        ("the hugepage counts unread", HEALTHY, Take::NoCounts),
        ("too few hugepages for the arena", short, Take::Nothing),
        (
            "the environment does not start, bus mastering off",
            (Stage::Environment, None),
            OFF,
        ),
        (
            "the environment names no core",
            (Stage::Environment, Some(Plant::Unconfigured)),
            OFF,
        ),
        (
            "the DMA posture refused, bus mastering off",
            (Stage::Registration, None),
            OFF,
        ),
        (
            "no memory for the header pool",
            (Stage::HeaderPool, None),
            Take::Nothing,
        ),
        (
            "no memory for the payload pool",
            (Stage::PayloadPool, None),
            Take::Nothing,
        ),
        (
            "the port's attach refused",
            (Stage::PortAttach, None),
            Take::Nothing,
        ),
        (
            "the port does not start",
            (Stage::PortStart, None),
            Take::Nothing,
        ),
        (
            "the environment does not start, bus mastering on",
            (Stage::Environment, None),
            ON,
        ),
    ]
}

fn changed(host: &Host, take: Take) {
    let below = |entry: &str| match entry.split_once('/') {
        Some(("sys", rest)) => host.sys.join(rest),
        Some(("proc", rest)) => host.proc.join(rest),
        _ => panic!("no scratch entry: {entry}"),
    };
    match take {
        Take::Gone(entry) => std::fs::remove_file(below(entry)).unwrap(),
        Take::Text(entry, text) => std::fs::write(below(entry), text).unwrap(),
        _ => {}
    }
}

fn walked(site: &Site, (fail, plant): (Stage, Option<Plant>), take: Take) -> Exited {
    let heard = Rc::new(RefCell::new(Vec::new()));
    let listener = Rc::clone(&heard);
    HEARD.set(Some(Box::new(move |line: &str| {
        listener.borrow_mut().push(line.to_owned());
    })));
    let words = &site.client.start;
    let ((out, _), (err, said)) = (Kept::over(&words.state), Kept::over(&words.state));
    let scene = Arc::new(Scene::default());
    let (counts, marks) = match take {
        Take::NoCounts => (reader(|| None) as Counts, Marks::default()),
        _ => counted(site.entry()),
    };
    let kept = Arc::clone(&scene);
    let prepare = move |process: &Process| {
        process.script.fail.set(Some(fail));
        process.script.plant.set(plant);
        match take {
            Take::Driver(driver) => process.script.driver.set(Some(driver)),
            Take::NoConfig => process.script.unopenable.set(true),
            Take::Function(command) => process.script.function.set(Some(command)),
            _ => changed(process.shown_host(), take),
        }
        kept.keep(process);
        Hooks::default()
    };
    let swept = Box::new(std::io::sink());
    let streams = Streams { out, err, swept };
    let start = (Kind::StartFail, words);
    let status = hosted_native(
        &site.host,
        start,
        process_latch(),
        prepare,
        &counts,
        streams,
    );
    HEARD.set(None);
    let said = lines_of(&said).into_iter().map(|(line, _)| line);
    Exited {
        status,
        heard: heard.borrow().clone(),
        said: said.collect(),
        stages: scene.steps(),
        marks: std::mem::take(&mut *marks.lock().unwrap()),
    }
}

/// Runs one start on a thread of its own and reports a park as a park.
fn told(site: &Arc<Site>, script: (Stage, Option<Plant>), take: Take) -> String {
    let (ending, ended) = mpsc::channel();
    let (given, parking) = (Arc::clone(site), ending.clone());
    let start = std::thread::spawn(move || {
        crate::storage::device::connect::HELD.set(Some(Box::new(move |why: &str| {
            let _ = parking.send(format!("PARKED: {why}"));
        })));
        let ran = walked(&given, script, take);
        let lines: Vec<String> = ran.heard.into_iter().chain(ran.said).collect();
        let lines = lines.join(" // ").replace('\n', " // ");
        let _ = ending.send(format!(
            "exit {} stages {:?}: {lines}",
            ran.status, ran.stages
        ));
    });
    let told = ended
        .recv_timeout(DEADLINE)
        .expect("the start ends or parks");
    std::mem::forget(start);
    told
}

/// Makes both directories anew at their paths, since a start that reached its guard keeps its locks for the
/// life of the process.
fn renewed(site: &Site) {
    for directory in [&site.client.bound, &site.client.state] {
        let stood = kept_files(directory);
        let mut aside = directory.clone().into_os_string();
        aside.push(".ended");
        let _ = std::fs::remove_dir_all(&aside);
        std::fs::rename(directory, &aside).unwrap();
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .unwrap();
        for (name, bytes) in stood {
            std::fs::write(directory.join(name), bytes).unwrap();
        }
    }
}

fn standing(site: &Site) -> String {
    let names = |directory: &Path| {
        let files = kept_files(directory);
        let earlier = |bytes: &[u8]| String::from_utf8_lossy(bytes).contains("run=earlier");
        let named = files.iter().map(|(name, bytes)| match earlier(bytes) {
            true => format!("{name}(earlier)"),
            false => name.clone(),
        });
        named.collect::<Vec<_>>().join("+")
    };
    format!(
        "state [{}] bound [{}]",
        names(&site.client.state),
        names(&site.client.bound)
    )
}

const ROWS: &str = "native::hosted_tests::boot_mark::morning::morning_client_rows";

#[test]
fn morning_client_rows() {
    crate::exact_child::run(ROWS, DEADLINE * 4, || {
        for (what, script, take) in rows() {
            let site = Arc::new(Site::new());
            let key = site.client.start.key_file.clone();
            let aside = key.with_extension("aside");
            if let Take::NoKey = take {
                std::fs::rename(&key, &aside).unwrap();
            }
            changed(&site.host, take);
            let gone = told(&site, script, take);
            let behind = standing(&site);
            let (host, root) = host();
            let _ = std::fs::remove_dir_all(&site.root);
            std::fs::rename(root, &site.root).unwrap();
            drop(host);
            if let Take::NoKey = take {
                std::fs::rename(&aside, &key).unwrap();
            }
            renewed(&site);
            let back = told(&site, HEALTHY, Take::Nothing);
            crate::native::morning_env_tests::morning_row(&format!(
                "ROW|client|{what}|{gone}|{behind}|back: {back}|{}",
                standing(&site)
            ));
        }
    });
}

const FILES: &str = "native::hosted_tests::boot_mark::morning::morning_client_open_files";

#[test]
fn morning_client_open_files() {
    crate::exact_child::run(FILES, DEADLINE * 8, || {
        let mut last = String::new();
        for more in 0..12 {
            let site = Arc::new(Site::new());
            let gone = crate::native::morning_env_tests::within_files(more, || {
                told(&site, HEALTHY, Take::Nothing)
            });
            let behind = standing(&site);
            renewed(&site);
            let back = told(&site, HEALTHY, Take::Nothing);
            let root = site.client.root.to_string_lossy().into_owned();
            let row = format!("{gone}|{behind}|back: {back}").replace(&root, "ROOT");
            if row != last {
                crate::native::morning_env_tests::morning_row(&format!(
                    "ROW|client files|{more} more|{row}"
                ));
            }
            last = row;
        }
    });
}
