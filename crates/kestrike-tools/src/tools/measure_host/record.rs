//! `text` sets the record's `exit` from the judgment alone, so a figure's record reads 0 even when `run` exits 3 on a failed write of the `HOST` lines.

use super::command::Call;
use super::figure::{Burst, Figures, Latency, Requests, Shared};
use super::unit::{Refusal, Unit, listed};
use crate::measure::judge::Verdict;
use crate::measure::samples::PhaseName;
use crate::measure::tape::quoted;
use crate::measure::workload::Workload;
use crate::tools::measure_pair::object;

const COUNTED: &str = "bytes of payload that ended inside the shared window: verified for the \
                       gets that hit, acknowledged for the fills";

macro_rules! members {
    ($($name:literal: $value:expr),* $(,)?) => {
        [$(($name.to_owned(), $value.to_string())),*]
    };
}

pub(super) fn or_null<T: ToString>(value: Option<T>) -> String {
    value.map_or("null".to_owned(), |value| value.to_string())
}

fn latency(latency: &Latency) -> String {
    let [submit, intended] = latency.submit_intended.each_ref().map(|side| {
        object(side.iter().map(|(name, ranks)| {
            let [value, low, high] = ranks.map(or_null);
            let ranks = members! { "value": value, "low": low, "high": high };
            (name.to_string(), object(ranks))
        }))
    });
    object(members! { "count": latency.count, "submit_us": submit, "intended_us": intended })
}

fn owner((unit, verdict): &(Unit, Verdict)) -> String {
    let lines = verdict.text().replace("MEASURE ", "");
    let lines = lines.lines().map(str::to_owned);
    let notes = verdict.notes().iter().map(|note| quoted(note));
    let queue = unit
        .queue
        .map(|[asked, held]| object(members! { "pairs_requested": asked, "pairs": held }));
    object(members! {
        "serial": unit.stated("serial"), "namespace": unit.stated("namespace"),
        "cpu": unit.cpu, "samples_sha256": unit.stated("samples_sha256"),
        "share_ppm": unit.generator_ppm, "measures": listed(lines), "notes": listed(notes),
        "clock": unit.stated("clock"), "shape_selected": unit.stated("shape_selected"),
        "queue": or_null(queue),
    })
}

fn phase(shared: &Shared, figures: &Figures) -> String {
    let owners = figures.owners.iter().zip(&shared.bytes);
    let owners = owners.map(|((unit, _), bytes)| {
        let (serial, rate) = (unit.stated("serial"), shared.rate(*bytes));
        object(members! { "serial": serial, "bytes": bytes, "bytes_per_s": rate })
    });
    let [_, hits, large, fills] = &figures.latencies;
    let split = (shared.name == PhaseName::Steady).then(|| {
        let split = members! {
            "hits": latency(hits), "large_hits": latency(large), "fills": latency(fills),
        };
        ("latency".to_owned(), object(split))
    });
    let ((begin_us, end_us), total) = (shared.window(), shared.total());
    let settled = shared.settled().map(|settled| {
        let (seconds, burst) = match settled.burst {
            Burst::Seconds(seconds) => (Some(seconds), None),
            Burst::Bytes(bytes) => (None, Some(bytes)),
        };
        let rate = |bytes: u128| bytes * 1_000_000 / u128::from(settled.us);
        let owners = figures.owners.iter().zip(&settled.bytes);
        let owners = owners.map(|((unit, _), bytes)| {
            let (serial, rate) = (unit.stated("serial"), rate(*bytes));
            object(members! { "serial": serial, "bytes": bytes, "bytes_per_s": rate })
        });
        let total = settled.bytes.iter().sum::<u128>();
        object(members! {
            "burst_s": or_null(seconds), "burst_bytes": or_null(burst),
            "begin_us": settled.begin_us, "owners": listed(owners), "bytes": total,
            "bytes_per_s": rate(total),
        })
    });
    let Requests {
        all,
        refused,
        failed,
    } = shared.requests;
    let requests = object(members! { "all": all, "refused": refused, "failed": failed });
    let own = members! {
        "phase": quoted(shared.name.word()), "begin_us": begin_us, "end_us": end_us,
        "owners": listed(owners), "bytes": total, "bytes_per_s": shared.rate(total),
        "settled": or_null(settled), "requests": requests,
    };
    object(own.into_iter().chain(split))
}

pub(super) fn text(call: &Call, judged: &Result<Figures, Refusal>) -> String {
    let (asked, workload, host) = call;
    let figures = judged.as_ref().ok();
    let alike = ["class", "seed", "tools_sha256", "shape", "bytes"];
    let first = figures.map(|figures| &figures.owners[0].0);
    let alike = alike.map(|key| (key.to_owned(), or_null(first.map(|unit| unit.stated(key)))));
    let run = "compare phases clock fills_in_flight journal bodies bounds recovery_share";
    let run = run.split(' ').map(|key| {
        let held = first.map(|unit| Some(unit.stated(key)).filter(|held| held != "null"));
        let held = held.map(|held| held.unwrap_or(quoted("unstated")));
        (key.replace("phases", "run_phases"), or_null(held))
    });
    let owners = figures.into_iter().flat_map(|figures| &figures.owners);
    let phases = figures.into_iter();
    let phases = phases.flat_map(|figures| figures.phases.iter().map(|one| phase(one, figures)));
    let delivered = figures.map(|figures| {
        let ppm = or_null(figures.delivered_ppm);
        object(members! { "requests": figures.delivered, "ppm": ppm })
    });
    let refusal = judged.as_ref().err().map(|refusal| {
        let serial = or_null(refusal.serial.as_deref().map(quoted));
        let (word, reason) = (quoted(refusal.word), quoted(&refusal.why));
        object(members! { "word": word, "serial": serial, "reason": reason })
    });
    let named = members! {
        "form": 1, "instance_type": or_null(host.product.as_deref().map(quoted)),
        "boot_id": quoted(&host.boot_id), "run": quoted(&asked.run), "cycle": asked.cycle,
        "kind": quoted(workload.kind()), "commit": quoted(&asked.commit),
        "executable_sha256": quoted(&asked.executable),
        "workload_sha256": quoted(workload.sha256()), "bound_ppm": asked.bound_ppm,
    };
    let outcome = members! {
        "extent": or_null(figures.map(|figures| {
            let (begin, end) = figures.extent;
            object(members! { "begin_us": begin, "end_us": end })
        })),
        "owners": listed(owners.map(owner)), "counted": quoted(COUNTED), "phases": listed(phases),
        "latency": or_null(figures.map(|figures| latency(&figures.latencies[0]))),
        "delivered": or_null(delivered), "condition": "null", "ceiling": "null", "share": "null",
        "exit": u8::from(judged.is_err()), "refusal": or_null(refusal),
    };
    let record = named.into_iter().chain(alike).chain(run).chain(outcome);
    format!("{}\n", object(record))
}

pub(super) fn lines(workload: &Workload, figures: &Figures) -> String {
    let mut text = String::new();
    let mut host = |name: &str, figure: [Option<String>; 3]| {
        let target = quoted(&format!("{}.{name}", workload.kind()));
        let [value, low, high] = figure.map(or_null);
        let line = members! { "target": target, "value": value, "low": low, "high": high };
        text += &format!("HOST {}\n", object(line));
    };
    for shared in &figures.phases {
        let rate = shared.rate(shared.total()).to_string();
        let name = format!("{}-throughput", shared.name.word());
        host(&name, [Some(rate), None, None]);
    }
    let millis = |us: u64| format!("{}.{:03}", us / 1000, us % 1000);
    for latency in &figures.latencies {
        for (side, on) in latency.submit_intended.iter().zip(["submit-", ""]) {
            for (quantile, ranks) in side {
                let name = format!("{on}{}-{quantile}", latency.name);
                host(&name, ranks.map(|value| value.map(millis)));
            }
        }
    }
    if let Some(ppm) = figures.delivered_ppm {
        host("steady-delivered-ppm", [Some(ppm.to_string()), None, None]);
    }
    text
}
