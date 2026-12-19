//! Setting `OAO31_OUT` to a file path enables JSON Lines recording in append mode.

use std::cell::RefCell;
use std::io::Write;

use super::hosts::Up;
use super::{Fleet, Live};
use crate::failover::records::{Host, ShardRecord, VolumeId, VolumeRecord};
use crate::storage::Readiness;

struct Watch {
    n: u64,
    cell: usize,
    pred: Host,
    volume: VolumeId,
    round: u64,
    last: String,
}

#[derive(Default)]
struct State {
    serial: u64,
    id: String,
    cells: Vec<String>,
    not_live: Vec<u64>,
    not_serving: Vec<u64>,
    rounds: u64,
    takeovers: u64,
    watches: Vec<Watch>,
}

thread_local! {
    static SEEN: RefCell<State> = RefCell::new(State::default());
}

fn emit(line: &str) {
    let Some(path) = std::env::var_os("OAO31_OUT") else {
        return;
    };
    let mut text = String::with_capacity(line.len() + 1);
    text.push_str(line);
    text.push('\n');
    let file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(path);
    if let Ok(mut file) = file {
        let _ = file.write_all(text.as_bytes());
    }
}

pub(crate) fn reset(scenario: &str, root: u64, identity: &str) {
    SEEN.with_borrow_mut(|state| {
        let serial = state.serial + 1;
        *state = State::default();
        state.serial = serial;
        state.id = format!("{:?}-{serial}", std::thread::current().id());
        emit(&format!(
            "{{\"k\":\"start\",\"fleet\":{:?},\"scenario\":{scenario:?},\"root\":{root},\"identity\":{identity:?}}}",
            state.id
        ));
    });
}

fn entry_of(volume: Option<&VolumeRecord>, host: Host) -> String {
    let Some(volume) = volume else {
        return "\"novolume\"".to_owned();
    };
    let Some((seq, event)) = volume.latest_entry(host) else {
        return "\"noentry\"".to_owned();
    };
    format!(
        "{{\"seq\":{seq},\"kind\":\"{:?}\",\"inst\":{},\"pair\":{},\"mark\":{},\"live\":{}}}",
        event.kind,
        event.instance.is_some(),
        volume.pinned(host, seq).is_some(),
        volume.deposed(host).is_some(),
        volume.live(host).is_some(),
    )
}

pub(crate) fn note_steps(r: usize, round: u64, fenced: &[(super::degraded::Kind, u32)]) {
    if fenced.is_empty() {
        return;
    }
    let steps: Vec<String> = (fenced.iter())
        .map(|(kind, shard)| format!("[\"{kind:?}\",{shard}]"))
        .collect();
    SEEN.with_borrow(|state| {
        emit(&format!(
            "{{\"k\":\"fstep\",\"fleet\":{:?},\"round\":{round},\"loop\":{r},\"steps\":[{}]}}",
            state.id,
            steps.join(",")
        ));
    });
}

impl Fleet<'_> {
    pub(super) fn outside_shard(&self, at: usize) -> Option<ShardRecord> {
        use crate::failover::records::Record as _;
        use crate::storage::store::Key;
        let store = self.store.0.borrow();
        let item = store.current(&Key::Shard(self.cells[at].placement.shard))?;
        ShardRecord::decode(&item.value).ok()
    }

    fn outside_up(&self, host: Host) -> char {
        let member = (self.topology.members.iter()).position(|of| of.host == host);
        match member.and_then(|m| self.hosts.get(m)).map(|actor| actor.up) {
            Some(Up::Running) => 'r',
            Some(Up::Paused) => 'p',
            Some(Up::Down) => 'd',
            None => '-',
        }
    }

    fn outside_watch(&self, volume: VolumeId, pred: Host) -> String {
        let held = self.volume_record(volume);
        format!(
            "{{\"entry\":{},\"up\":\"{}\"}}",
            entry_of(held.as_ref(), pred),
            self.outside_up(pred)
        )
    }

    pub(super) fn outside_round(&self, live: &Live<'_>) {
        if std::env::var_os("OAO31_OUT").is_none() {
            return;
        }
        let round = self.round;
        SEEN.with_borrow_mut(|state| {
            if state.cells.len() != self.cells.len() {
                state.cells = vec![String::new(); self.cells.len()];
                state.not_live = vec![0; self.cells.len()];
                state.not_serving = vec![0; self.cells.len()];
            }
            state.rounds += 1;
            let id = state.id.clone();
            for at in 0..self.cells.len() {
                let Some(record) = self.outside_shard(at) else {
                    continue;
                };
                let volume = self.volume_record(record.active);
                let shard = self.cells[at].placement.shard;
                let serving = live.iter().flatten().find(|serving| serving.shard == shard);
                let stands = serving.is_some_and(|serving| serving.duty_exit.is_none());
                let ready = serving.is_some_and(|serving| {
                    serving.rising.is_none() && serving.owner.readiness() == Readiness::Live
                });
                let tenure = match (serving.is_some(), stands, ready) {
                    (false, ..) => "none",
                    (true, false, _) => "ended",
                    (true, true, false) => "rising",
                    (true, true, true) => "live",
                };
                state.not_live[at] += u64::from(!(stands && ready));
                let auth = serving.map(|serving| serving.owner.authority_report().state);
                let serves = auth == Some(crate::failover::serving::State::Serving);
                state.not_serving[at] += u64::from(!(stands && ready && serves));
                let auth = auth.map_or("none".to_owned(), |state| format!("{state:?}"));
                let exit = serving.and_then(|serving| serving.duty_exit.as_ref());
                let exit = exit.map_or("null".to_owned(), |exit| {
                    let text: String = format!("{exit:?}").chars().take(60).collect();
                    format!("{text:?}")
                });
                let by = self.topology.members[self.cells[at].holder].host.get();
                let standby = record.standby;
                let tuple = format!(
                    "\"shard\":{},\"g\":{},\"att\":{},\"owner\":{},\"standby\":{},\"active\":{:?},\"entry\":{},\"sentry\":{},\"state\":\"{tenure}\",\"auth\":\"{auth}\",\"by\":{by},\"up\":\"{}\",\"sup\":\"{}\",\"exit\":{exit}",
                    shard.get(),
                    record.generation.get(),
                    record.attempts,
                    record.owner.get(),
                    standby.map_or("null".to_owned(), |host| host.get().to_string()),
                    record.active.as_str(),
                    entry_of(volume.as_ref(), record.owner),
                    standby.map_or("null".to_owned(), |host| entry_of(volume.as_ref(), host)),
                    self.outside_up(record.owner),
                    standby.map_or('-', |host| self.outside_up(host)),
                );
                if state.cells[at] != tuple {
                    emit(&format!(
                        "{{\"k\":\"st\",\"fleet\":{id:?},\"round\":{round},\"cell\":{at},{tuple}}}"
                    ));
                    state.cells[at] = tuple;
                }
            }
            for watch in &mut state.watches {
                let now = self.outside_watch(watch.volume, watch.pred);
                if now != watch.last {
                    emit(&format!(
                        "{{\"k\":\"pred\",\"fleet\":{id:?},\"n\":{},\"cell\":{},\"round\":{round},\"behind\":{},\"now\":{now}}}",
                        watch.n,
                        watch.cell,
                        round - watch.round
                    ));
                    watch.last = now;
                }
            }
        });
    }

    pub(super) fn outside_takeover(
        &self,
        at: usize,
        member: usize,
        before: Option<ShardRecord>,
        ending: &str,
    ) {
        if std::env::var_os("OAO31_OUT").is_none() {
            return;
        }
        let (Some(before), Some(after)) = (before, self.outside_shard(at)) else {
            return;
        };
        let succ = self.topology.members[member].host;
        let short: String = ending.chars().take(120).collect();
        let moved = after.owner == succ
            && before.owner != succ
            && after.attempts > before.attempts
            && after.generation == before.generation;
        let round = self.round;
        let zone = self.cells[at].placement.zone;
        let doubled = self.zones.iter().any(|double| double.zone == zone);
        let loops: Vec<String> = (self.reconcilers.iter())
            .filter(|actor| actor.zone == zone)
            .map(|actor| (actor.status == super::reconcile::Status::Running).to_string())
            .collect();
        let loops = format!("\"double\":{doubled},\"loops\":[{}]", loops.join(","));
        let shard = after.shard.get();
        if !moved {
            SEEN.with_borrow(|state| {
                emit(&format!(
                    "{{\"k\":\"period\",\"fleet\":{:?},\"round\":{round},\"cell\":{at},\"shard\":{shard},\"owner\":{},\"att\":{},\"succ\":{},\"wrote\":{},{loops},\"ending\":{short:?}}}",
                    state.id,
                    after.owner.get(),
                    after.attempts,
                    succ.get(),
                    after != before,
                ));
            });
            return;
        }
        let pred = before.owner;
        let volume = self.volume_record(after.active);
        let entry = entry_of(volume.as_ref(), pred);
        let last = self.outside_watch(after.active, pred);
        SEEN.with_borrow_mut(|state| {
            state.takeovers += 1;
            let n = state.takeovers;
            emit(&format!(
                "{{\"k\":\"take\",\"fleet\":{:?},\"n\":{n},\"round\":{round},\"cell\":{at},\"shard\":{shard},\"pred\":{},\"succ\":{},\"att\":{},\"pred_up\":\"{}\",\"entry\":{entry},\"same_volume\":{},{loops},\"ending\":{short:?}}}",
                state.id,
                pred.get(),
                succ.get(),
                after.attempts,
                self.outside_up(pred),
                before.active == after.active,
            ));
            state.watches.push(Watch {
                n,
                cell: at,
                pred,
                volume: after.active,
                round,
                last,
            });
        });
    }

    pub(super) fn outside_end(&self) {
        SEEN.with_borrow(|state| {
            for attempt in &self.log.takeovers {
                let refused = attempt.refused.as_deref().map_or("null".to_owned(), |text| format!("{text:?}"));
                emit(&format!(
                    "{{\"k\":\"attempt\",\"fleet\":{:?},\"shard\":{},\"host\":{},\"round\":{},\"refused\":{refused},\"commands\":{}}}",
                    state.id,
                    attempt.shard,
                    attempt.host,
                    attempt.round,
                    attempt.commands.len(),
                ));
            }
        });
        SEEN.with_borrow(|state| {
            let dark: Vec<String> = state.not_live.iter().map(u64::to_string).collect();
            let unserved: Vec<String> = state.not_serving.iter().map(u64::to_string).collect();
            emit(&format!(
                "{{\"k\":\"end\",\"fleet\":{:?},\"round\":{},\"rounds\":{},\"not_live\":[{}],\"not_serving\":[{}]}}",
                state.id,
                self.round,
                state.rounds,
                dark.join(","),
                unserved.join(",")
            ));
        });
    }
}

type Kept = (
    usize,
    usize,
    VolumeId,
    crate::failover::detect::host::Revalidated,
);

thread_local! {
    static FLOW: RefCell<(Vec<String>, Vec<String>)> = const { RefCell::new((Vec::new(), Vec::new())) };
    static INTENTS: RefCell<Vec<Kept>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn reset_flow() {
    FLOW.with_borrow_mut(|flow| *flow = (Vec::new(), Vec::new()));
    INTENTS.with_borrow_mut(Vec::clear);
}

fn intent() -> bool {
    std::env::var_os("OAO31_INTENT").is_some()
}

impl Fleet<'_> {
    pub(super) fn outside_flow(&self) {
        if std::env::var_os("OAO31_OUT").is_none() {
            return;
        }
        let round = self.round;
        let id = SEEN.with_borrow(|state| state.id.clone());
        FLOW.with_borrow_mut(|(cells, hosts)| {
            if cells.len() != self.cells.len() {
                *cells = vec![String::new(); self.cells.len()];
            }
            if hosts.len() != self.hosts.len() {
                *hosts = vec![String::new(); self.hosts.len()];
            }
            for at in 0..self.cells.len() {
                let Some(record) = self.outside_shard(at) else {
                    continue;
                };
                let shard = record.shard.get();
                let target = crate::failover::retire::Target::of(&record);
                let standby = record.standby;
                let member = standby
                    .and_then(|host| self.topology.members.iter().position(|of| of.host == host));
                let last = member
                    .and_then(|member| self.witnessed.get(&(member, shard)))
                    .and_then(|seen| seen.iter().find(|(of, _)| *of == target))
                    .map(|&(_, last)| last);
                let flowing = last.is_some_and(|last| round.saturating_sub(last) <= 2);
                let now = format!(
                    "\"shard\":{shard},\"att\":{},\"standby\":{},\"flowing\":{flowing}",
                    record.attempts,
                    standby.map_or("null".to_owned(), |host| host.get().to_string()),
                );
                if cells[at] != now {
                    emit(&format!(
                        "{{\"k\":\"wit\",\"fleet\":{id:?},\"round\":{round},\"cell\":{at},{now},\"last\":{}}}",
                        last.map_or("null".to_owned(), |last| last.to_string()),
                    ));
                    cells[at] = now;
                }
            }
            for (member, actor) in self.hosts.iter().enumerate() {
                let t = self.detector_now() + self.agent_phase(member);
                let healthy = actor.agent.as_ref().map(|agent| agent.healthy(t));
                let now = format!(
                    "\"host\":{},\"healthy\":{}",
                    actor.host.get(),
                    healthy.map_or("null".to_owned(), |healthy| healthy.to_string()),
                );
                if hosts[member] != now {
                    emit(&format!(
                        "{{\"k\":\"health\",\"fleet\":{id:?},\"round\":{round},{now}}}"
                    ));
                    hosts[member] = now;
                }
            }
        });
    }

    pub(super) fn outside_intent_note(
        &self,
        at: usize,
        member: usize,
        volume: VolumeId,
        witness: crate::failover::detect::host::Revalidated,
    ) {
        if !intent() {
            return;
        }
        INTENTS.with_borrow_mut(|kept| {
            kept.retain(|&(cell, of, ..)| (cell, of) != (at, member));
            kept.push((at, member, volume, witness));
        });
    }

    pub(super) fn outside_intent_round(&mut self) {
        if !intent() {
            return;
        }
        let kept: Vec<Kept> = INTENTS.with_borrow(Vec::clone);
        let mut stands = Vec::new();
        for (at, member, volume, witness) in kept {
            let Some(record) = self.outside_shard(at) else {
                continue;
            };
            let host = self.topology.members[member].host;
            let same = crate::failover::retire::Target::of(&record) == witness.target
                && record.standby == Some(host)
                && record.active == volume;
            if !same {
                continue;
            }
            stands.push((at, member, volume, witness));
            let marked = (self.volume_record(volume))
                .is_some_and(|held| held.deposed(record.owner).is_some());
            let queued = (self.nominated.iter()).any(|&(of, on, ..)| (of, on) == (member, volume));
            if marked && !queued && self.hosts[member].up == Up::Running {
                let again = crate::failover::detect::host::Revalidated {
                    until_us: u64::MAX,
                    ..witness
                };
                let t = self.detector_now() + self.agent_phase(member);
                self.deliver(member, volume, again, t);
                let id = SEEN.with_borrow(|state| state.id.clone());
                emit(&format!(
                    "{{\"k\":\"intent\",\"fleet\":{id:?},\"round\":{},\"cell\":{at},\"shard\":{},\"succ\":{}}}",
                    self.round,
                    record.shard.get(),
                    host.get(),
                ));
            }
        }
        INTENTS.with_borrow_mut(|kept| *kept = stands);
    }
}
