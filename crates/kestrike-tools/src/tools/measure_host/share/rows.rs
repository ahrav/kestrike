use super::pairs::Judged;
use crate::measure::tape::quoted;
use crate::tools::measure_pair::object;

pub(super) fn members<'m>(members: impl IntoIterator<Item = (&'m str, String)>) -> String {
    let members = members.into_iter();
    object(members.map(|(name, value)| (name.to_owned(), value)))
}

impl Judged {
    fn stated(&self, name: &str) -> String {
        let build = self.build.as_ref();
        quoted(build.map_or("unstated", |build| build.get(name)))
    }
}

pub(super) fn series(judged: &Judged) -> String {
    let (series, ceiling) = (&judged.series, &judged.ceiling);
    let (metric, load) = series.words();
    let set = |name: &str| quoted(ceiling.settings.get(name));
    members([
        ("sha256", quoted(&series.sha256)),
        ("metric", quoted(metric)),
        ("load", quoted(load)),
        ("condition", quoted(&series.condition)),
        ("burst_s", series.burst_s.to_string()),
        (
            "population",
            series.workload.population_objects().to_string(),
        ),
        ("commit", quoted(&series.commit)),
        ("executable_sha256", quoted(&series.executable)),
        ("instance_type", set("instance")),
        ("boot_id", set("boot")),
        ("drives", set("drives")),
        ("span_bytes", set("span")),
        ("road", set("road")),
        ("rung", set("rung")),
        ("climbed", quoted(&ceiling.shapes)),
        (
            "ceiling_bytes_per_s",
            format!("{:.0}", ceiling.payload_per_s),
        ),
        ("shape", judged.stated("shape")),
        ("compare", judged.stated("compare")),
        ("clock", judged.stated("clock")),
        ("journal", judged.stated("journal")),
        ("shape_selected", judged.stated("shape selected")),
        ("queue_pairs", judged.stated("queue pairs")),
        ("run_phases", judged.stated("phases")),
        ("pairs_set", series.set.to_string()),
    ])
}
