use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Move {
    Release,
    Detach,
    PassTheUnit,
    UnitOff,
    DirectoryAway,
    Reboot,
    UnitRuns,
}

#[derive(Debug, Clone, Copy)]
struct File {
    serves: bool,
    names: bool,
}

struct Site {
    sets: [Holds; 2],
    host: Host,
    leaver: bool,
    file: Option<File>,
    stands: [bool; 2],
    at: [Option<&'static str>; 2],
    boots: usize,
    said: Vec<String>,
}

const UNIT: &str = include_str!("../../../../kestrike-bind.service");

fn unit_state(status: u8) -> &'static str {
    assert!(UNIT.lines().any(|line| line == "RemainAfterExit=yes"));
    if status == 0 { "active" } else { "failed" }
}

const BOOTS: [&str; 4] = [
    BOOT,
    LATER_BOOT,
    "6f2a9a1c-0000-4000-8000-000000000003",
    "6f2a9a1c-0000-4000-8000-000000000004",
];

fn placed(sets: [Holds; 2], at: [Option<&'static str>; 2]) -> Layout {
    let mut layout: Layout = Vec::new();
    for b in [false, true] {
        if sets[usize::from(b)] != NONE {
            layout.push((Device::DiskOf(b), at[usize::from(b)]));
        }
        if sets[usize::from(b)].eni && at[usize::from(b)].is_some() {
            let eni = Device::EniOf(b);
            layout.push((eni, Some(recorded(eni))));
        }
    }
    layout.push((Device::Root, Some(ROOT_AT)));
    layout.push((Device::Primary, Some(PRIMARY_AT)));
    layout
}

impl Site {
    fn new(sets: [Holds; 2], leaver: bool, serves: bool) -> Self {
        let at = [Some(X), (sets[1] != NONE).then_some(Y)];
        let host = Host::new(sets, &placed(sets, at), BOOTS[0], false);
        let two = sets[1] != NONE;
        for b in [serves, !serves] {
            if sets[usize::from(b)] != NONE {
                let (line, status, _) = host.act(Act::Bind(b));
                assert_eq!(status, 0, "premise: {line}");
            }
        }
        Self {
            sets,
            host,
            leaver,
            file: Some(File { serves, names: two }),
            stands: [true, two],
            at,
            boots: 0,
            said: Vec::new(),
        }
    }

    fn stayer(&self) -> Option<bool> {
        (self.sets[usize::from(!self.leaver)] != NONE).then_some(!self.leaver)
    }

    fn by_hand(&mut self, act: Act) -> (String, u8) {
        let (Act::Unit(b) | Act::Alone(b) | Act::Bind(b) | Act::Release(b)) = act;
        self.host.names = [self.stands[1], self.stands[0]];
        let _ = b;
        let (line, status, _) = self.host.act(act);
        (line, status)
    }

    fn boot(&mut self, at: [Option<&'static str>; 2]) {
        self.boots += 1;
        let at = [0, 1].map(|b| self.at[b].and(at[b]));
        let records = self.host.world.records();
        self.host = Walk {
            sets: self.sets,
            records,
            layout: placed(self.sets, at),
            replaced: false,
            boot: BOOTS[self.boots],
        }
        .host();
        for (b, stands) in [false, true].into_iter().zip(self.stands) {
            if !stands {
                fs::remove_dir_all(self.host.world.dir(owner(b))).unwrap();
            }
        }
        self.at = at;
    }

    fn unit(&mut self) -> String {
        let Some(file) = self.file else {
            return "no unit".to_owned();
        };
        self.host.names = [file.names; 2];
        let (line, status, _) = self.host.act(Act::Unit(file.serves));
        let line = line.split(['{', '\n']).next().unwrap().trim().to_owned();
        format!("{} ({line} {status})", unit_state(status))
    }
}

impl Site {
    fn step(&mut self, step: Move, at: [Option<&'static str>; 2]) {
        let l = self.leaver;
        let said = match step {
            Move::Release => {
                let (line, status) = self.by_hand(Act::Release(l));
                format!(
                    "{} {status}",
                    line.split(['{', '\n']).next().unwrap().trim()
                )
            }
            Move::Detach => {
                let from = self.at[usize::from(l)].take().unwrap();
                self.host.world.leave(from);
                if self.sets[usize::from(l)].eni {
                    let name = if l { "ens7" } else { ENI_NETDEV };
                    strip_eni(&self.host.world.fixture, name, recorded(Device::EniOf(l)));
                }
                "detached".to_owned()
            }
            Move::PassTheUnit => {
                let serves = !l;
                let names = self.stands[usize::from(l)];
                self.file = Some(File { serves, names });
                format!("the file names the one who stays, names the leaver's directory {names}")
            }
            Move::UnitOff => {
                self.file = None;
                "no unit".to_owned()
            }
            Move::DirectoryAway => {
                fs::remove_dir_all(self.host.world.dir(owner(l))).unwrap();
                self.stands[usize::from(l)] = false;
                if let Some(file) = &mut self.file {
                    file.names = false;
                }
                "his directory and his name are gone".to_owned()
            }
            Move::Reboot => {
                self.boot(at);
                "rebooted".to_owned()
            }
            Move::UnitRuns => self.unit(),
        };
        self.said.push(format!("{step:?}: {said}"));
    }

    fn who(&self, b: bool) -> &'static str {
        if !self.stands[usize::from(b)] {
            return "no directory";
        }
        match self.host.key()[usize::from(b)] {
            0 => "no record",
            1 => "earlier record",
            2 => "bound",
            _ => "record of this boot, not bound",
        }
    }
}

fn order(site: &Site, client_ran: bool, serves: bool) -> Vec<Move> {
    use Move::*;
    let unit = match (site.stayer(), serves == site.leaver) {
        (Some(_), true) => vec![PassTheUnit],
        (None, _) => vec![UnitOff],
        (Some(_), false) => vec![],
    };
    match client_ran {
        false => [vec![Release, Detach], unit, vec![DirectoryAway]].concat(),
        true => [unit, vec![Reboot, UnitRuns, Release, Detach, DirectoryAway]].concat(),
    }
}

fn placements(two: bool) -> Vec<(&'static str, [Option<&'static str>; 2])> {
    match two {
        true => vec![
            ("same", [Some(X), Some(Y)]),
            ("first moved", [Some(Z), Some(Y)]),
            ("second moved", [Some(X), Some(Z)]),
            ("exchanged", [Some(Y), Some(X)]),
        ],
        false => vec![("same", [Some(X), None]), ("first moved", [Some(Z), None])],
    }
}

#[test]
fn planned_leaving_stopped_behind_each_act_by_a_reboot() {
    let layouts = [
        ("volumes", [EBS, EBS]),
        ("volumes with interfaces", [EBS_ENI, EBS_ENI]),
        ("one owner", [EBS, NONE]),
    ];
    for (what, sets) in layouts {
        let two = sets[1] != NONE;
        for leaver in if two { vec![false, true] } else { vec![false] } {
            for client_ran in [false, true] {
                for (where_, at) in placements(two) {
                    let whole = order(&Site::new(sets, leaver, false), client_ran, false);
                    for cut in 0..=whole.len() {
                        let mut site = Site::new(sets, leaver, false);
                        for &step in &whole[..cut] {
                            site.step(step, at);
                        }
                        let done = site.said.join("; ");
                        let ended = site.who(leaver);
                        let stays = site.stayer().map(|b| site.who(b)).unwrap_or("nobody");
                        if cut == whole.len() {
                            println!(
                                "\nWHOLE | {what} | leaver {} the unit serves | client ran {client_ran} | {where_} | leaver {ended} | stayer {stays} | {done}",
                                if leaver {
                                    "is not the one"
                                } else {
                                    "is the one"
                                }
                            );
                        }
                        site.boot(at);
                        let unit = site.unit();
                        let (leaver_then, stayer_then) = (
                            site.who(leaver),
                            site.stayer().map(|b| site.who(b)).unwrap_or("nobody"),
                        );
                        let by_hand = match site.stayer() {
                            Some(b) if stayer_then != "bound" => {
                                let (line, status) = site.by_hand(Act::Unit(b));
                                format!("by hand {line} {status}")
                            }
                            _ => "-".to_owned(),
                        };
                        println!(
                            "CUT | {what} | leaver {} the unit serves | client ran {client_ran} | {where_} | behind {:?} | unit {unit} | leaver {leaver_then} | stayer {stayer_then} {by_hand}",
                            if leaver {
                                "is not the one"
                            } else {
                                "is the one"
                            },
                            whole[..cut].last(),
                        );
                    }
                }
            }
        }
    }
}

fn detached_release(site: &mut Site) -> String {
    let l = site.leaver;
    let binder = site.host.world.tool(owner(l));
    let other = !l;
    let others: Vec<PathBuf> = (site.stands[usize::from(other)] && site.stayer().is_some())
        .then(|| site.host.world.dir(owner(other)))
        .into_iter()
        .collect();
    let ended = binder.release_expecting(&others, volume(l), true).0;
    assert!(binder.kernel.writes.take().is_empty());
    match ended {
        Ok(Released::Cleared { .. }) => "cleared 0".to_owned(),
        Ok(_) => "released 0".to_owned(),
        Err(BindError::EarlierBoot(_)) => "Mappings(Boot) 1".to_owned(),
        Err(error) => format!("{error} 1"),
    }
}

#[test]
fn planned_leaving_in_two_shorter_orders() {
    use Move::*;
    for (what, sets) in [("volumes", [EBS, EBS]), ("one owner", [EBS, NONE])] {
        let two = sets[1] != NONE;
        let unit = if two { PassTheUnit } else { UnitOff };
        let served = vec![
            (
                "the unit's act behind the release",
                vec![Release, unit, Detach, DirectoryAway],
            ),
            (
                "no release behind the reboot",
                vec![unit, Reboot, UnitRuns, Detach, DirectoryAway],
            ),
            (
                "the unit first, then the release",
                vec![unit, Release, Detach, DirectoryAway],
            ),
        ];
        let other = vec![
            (
                "the unit's act behind the release",
                vec![Release, Detach, DirectoryAway],
            ),
            (
                "no release behind the reboot",
                vec![Reboot, UnitRuns, Detach, DirectoryAway],
            ),
        ];
        for leaver in if two { vec![false, true] } else { vec![false] } {
            for (name, whole) in if leaver { &other } else { &served } {
                let (mut cuts, mut failed, mut unbound) = (0, 0, 0);
                for (_, at) in placements(two) {
                    for cut in 1..=whole.len() {
                        let mut site = Site::new(sets, leaver, false);
                        for &step in &whole[..cut] {
                            site.step(step, at);
                        }
                        site.boot(at);
                        let unit = site.unit();
                        cuts += 1;
                        failed += u32::from(unit.starts_with("failed"));
                        unbound += u32::from(site.stayer().is_some_and(|b| site.who(b) != "bound"));
                    }
                }
                println!(
                    "\nORDER | {what} | leaver served {} | {name} | reboots {cuts} | unit failed {failed} | stayer not bound by the unit {unbound}",
                    !leaver
                );
            }
            for (where_, at) in placements(two) {
                let whole = order(&Site::new(sets, leaver, false), true, false);
                let mut site = Site::new(sets, leaver, false);
                for &step in whole.iter().take_while(|&&step| step != Detach) {
                    site.step(step, at);
                }
                let said = site.said.last().unwrap().clone();
                site.step(Detach, at);
                let plain = site.by_hand(Act::Release(leaver));
                let word = if site.who(leaver) == "no record" {
                    "-".to_owned()
                } else {
                    detached_release(&mut site)
                };
                println!(
                    "BEHIND | {what} | leaver served {} | {where_} | {said} | behind the detach: {} {}, --detached: {word} | leaver {}",
                    !leaver,
                    plain.0.split(['{', '\n']).next().unwrap().trim(),
                    plain.1,
                    site.who(leaver)
                );
            }
        }
    }
}

fn page_of(path: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    let text = fs::read_to_string(path).unwrap();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn a_reboot_behind_any_act_of_a_planned_leaving_leaves_the_unit_a_run_that_exits_0() {
    let page = page_of("../../docs/runbooks/failover/RB-retirement.md");
    let release = "make the release of RB-bind-volume step 3's Rollback while the volume";
    assert!(page.contains(release), "premise: the order of the page");
    let behind_the_detach = page.contains("where no client ran, that act comes behind the detach");
    let mut failed = Vec::new();
    for two in [true, false] {
        let sets = if two { [EBS, EBS] } else { [EBS, NONE] };
        let unit = if two {
            Move::PassTheUnit
        } else {
            Move::UnitOff
        };
        let whole = match behind_the_detach {
            true => [Move::Release, Move::Detach, unit, Move::DirectoryAway],
            false => [unit, Move::Release, Move::Detach, Move::DirectoryAway],
        };
        for cut in 0..=whole.len() {
            let at = [Some(X), Some(Y)];
            let mut site = Site::new(sets, false, false);
            for &step in &whole[..cut] {
                site.step(step, at);
            }
            site.boot(at);
            let unit = site.unit();
            if unit.starts_with("failed") {
                failed.push(format!(
                    "two owners {two}, behind {:?}: {unit}",
                    whole[..cut].last()
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("; "));
}
