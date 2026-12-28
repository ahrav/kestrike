use super::command::Asked;
use super::figure::{Figures, Latency, Owner, Ranked, STEADY, Shared};
use super::unit::{Host, Refusal};
use crate::measure::tape::quoted;
use crate::measure::workload::Workload;
use crate::tools::measure_pair::object;

const COUNTED: &str = "bytes of payload that ended inside the shared window: verified for the \
                       gets that hit, acknowledged for the fills";

fn or_null<T: ToString>(value: Option<T>) -> String {
    value.map_or("null".to_owned(), |value| value.to_string())
}

fn listed(items: impl Iterator<Item = String>) -> String {
    format!("[{}]", items.collect::<Vec<_>>().join(", "))
}

fn members<'m>(members: impl IntoIterator<Item = (&'m str, String)>) -> String {
    let members = members.into_iter();
    object(members.map(|(name, value)| (name.to_owned(), value)))
}

fn latency(latency: &Latency) -> String {
    let side = |side: &[Ranked]| {
        members(side.iter().map(|ranked| {
            let [low, high] = ranked.interval.map(or_null);
            let value = ranked.value.to_string();
            let ranks = [("value", value), ("low", low), ("high", high)];
            (ranked.name, members(ranks))
        }))
    };
    members([
        ("count", latency.count.to_string()),
        ("submit_us", side(&latency.submit)),
        ("intended_us", side(&latency.intended)),
    ])
}

fn owner(owner: &Owner) -> String {
    let unit = &owner.unit;
    let lines = owner.verdict.text();
    let lines = lines
        .lines()
        .map(|line| line.trim_start_matches("MEASURE ").to_owned());
    let notes = owner.verdict.notes().iter().map(|note| quoted(note));
    let own = [
        ("serial", quoted(&unit.serial)),
        ("namespace", quoted(&unit.namespace)),
        ("cpu", unit.cpu.to_string()),
        ("samples_sha256", quoted(&unit.samples_sha256)),
        ("share_ppm", unit.generator_ppm.to_string()),
        ("measures", listed(lines)),
        ("notes", listed(notes)),
    ];
    members(own.into_iter().chain(unit.carried.clone()))
}

fn phase(at: usize, shared: &Shared, figures: &Figures) -> String {
    let rate = |bytes: u128| shared.rate(bytes).to_string();
    let owners = figures.owners.iter().zip(&shared.bytes);
    let owners = owners.map(|(owner, bytes)| {
        members([
            ("serial", quoted(&owner.unit.serial)),
            ("bytes", bytes.to_string()),
            ("bytes_per_s", rate(*bytes)),
        ])
    });
    let split = (at == STEADY).then(|| {
        let split = members([
            ("hits", latency(&figures.hits)),
            ("large_hits", latency(&figures.large_hits)),
            ("fills", latency(&figures.fills)),
        ]);
        ("latency", split)
    });
    let own = [
        ("phase", quoted(shared.name.word())),
        ("begin_us", shared.begin_us.to_string()),
        ("end_us", shared.end_us.to_string()),
        ("owners", listed(owners)),
        ("bytes", shared.total().to_string()),
        ("bytes_per_s", rate(shared.total())),
    ];
    members(own.into_iter().chain(split))
}

pub(super) fn text(
    asked: &Asked,
    workload: &Workload,
    host: &Host,
    judged: &Result<Figures, Refusal>,
) -> String {
    let null = || "null".to_owned();
    let figures = judged.as_ref().ok();
    let alike = figures.map(|figures| figures.owners[0].unit.alike.clone());
    let alike = alike.unwrap_or_else(|| super::unit::ALIKE.map(|key| (key, null())));
    let owners = figures.into_iter().flat_map(|figures| &figures.owners);
    let phases = figures.into_iter().flat_map(|figures| {
        let phases = figures.phases.iter().enumerate();
        phases.map(|(at, shared)| phase(at, shared, figures))
    });
    let delivered = figures.map(|figures| {
        members([
            ("requests", figures.delivered.to_string()),
            ("ppm", figures.delivered_ppm.to_string()),
        ])
    });
    let refusal = judged.as_ref().err().map(|refusal| {
        members([
            ("word", quoted(refusal.word)),
            ("serial", or_null(refusal.serial.as_deref().map(quoted))),
            ("reason", quoted(&refusal.why)),
        ])
    });
    let product = host.product.as_deref().map(quoted);
    let named = [
        ("form", "1".to_owned()),
        ("instance_type", or_null(product)),
        ("boot_id", quoted(&host.boot_id)),
        ("run", quoted(&asked.run)),
        ("cycle", asked.cycle.to_string()),
        ("kind", quoted(workload.kind())),
        ("commit", quoted(&asked.commit)),
        ("executable_sha256", quoted(&asked.executable)),
        ("workload_sha256", quoted(workload.sha256())),
        ("bound_ppm", asked.bound_ppm.to_string()),
    ];
    let outcome = [
        ("owners", listed(owners.map(owner))),
        ("counted", quoted(COUNTED)),
        ("phases", listed(phases)),
        (
            "latency",
            or_null(figures.map(|figures| latency(&figures.pooled))),
        ),
        ("delivered", or_null(delivered)),
        ("condition", null()),
        ("ceiling", null()),
        ("share", null()),
        ("exit", u8::from(judged.is_err()).to_string()),
        ("refusal", or_null(refusal)),
    ];
    let record = named.into_iter().chain(alike).chain(outcome);
    format!("{}\n", members(record))
}

pub(super) fn lines(workload: &Workload, figures: &Figures) -> String {
    let mut text = String::new();
    let mut host = |name: String, value: String, interval: [Option<String>; 2]| {
        let [low, high] = interval.map(or_null);
        let target = quoted(&format!("{}.{name}", workload.kind()));
        let line = [
            ("target", target),
            ("value", value),
            ("low", low),
            ("high", high),
        ];
        text += &format!("HOST {}\n", members(line));
    };
    for shared in &figures.phases {
        let rate = shared.rate(shared.total()).to_string();
        host(
            format!("{}-throughput", shared.name.word()),
            rate,
            [None, None],
        );
    }
    let millis = |us: u64| format!("{}.{:03}", us / 1000, us % 1000);
    for (name, latency) in [
        ("request-latency", &figures.pooled),
        ("hit-latency", &figures.hits),
        ("hit-latency-large", &figures.large_hits),
        ("fill-latency", &figures.fills),
    ] {
        for (side, side_name) in [(&latency.submit, "submit-"), (&latency.intended, "")] {
            for ranked in side {
                let interval = ranked.interval.map(|end| end.map(millis));
                let name = format!("{side_name}{name}-{}", ranked.name);
                host(name, millis(ranked.value), interval);
            }
        }
    }
    let ppm = figures.delivered_ppm.to_string();
    host("steady-delivered-ppm".to_owned(), ppm, [None, None]);
    text
}
