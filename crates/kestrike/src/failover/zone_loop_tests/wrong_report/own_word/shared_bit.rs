use super::*;

fn owned(mesh: &Mesh, number: u64) -> Vec<u32> {
    let edges = mesh.edges().into_iter();
    let own = edges.filter(|edge| edge.0 == number);
    own.map(|edge| edge.2).collect()
}

struct Away {
    owned: usize,
    serving: usize,
    moved: usize,
    bare_ticks: usize,
    bare_most: usize,
}

fn one(number: u64, held: bool, ticks: usize) -> Away {
    let mut mesh = Mesh::settled(ZONE);
    let own = owned(&mesh, number);
    let quiet = own[0];
    let from = mesh.lab.cell.now_us;
    mesh.hush(number, quiet);
    if held {
        mesh.held.insert((number, quiet), from);
    }
    mesh.run(ticks);
    let moves = mesh.moves(from);
    let away = |moved: &&(u32, u64, u64, u64)| moved.1 == number && moved.0 != quiet;
    let bare = &mesh.lab.figures.bare;
    Away {
        owned: own.len(),
        serving: moves.iter().filter(away).count(),
        moved: moves.len(),
        bare_ticks: bare.iter().filter(|count| **count > 0).count(),
        bare_most: bare.iter().copied().max().unwrap_or(0),
    }
}

#[test]
fn one_quiet_or_held_process_moves_the_other_shards_of_its_host_away_from_processes_that_serve() {
    for (held, ticks) in [(false, 20), (true, 14)] {
        let mut owned = 0;
        let mut serving = Vec::new();
        let mut moved = 0;
        let mut bare = Vec::new();
        for number in 1..=ZONE.0 {
            let away = one(number, held, ticks);
            owned += away.owned;
            moved += away.moved;
            serving.push(away.serving);
            bare.push((away.bare_ticks, away.bare_most));
        }
        let total: usize = serving.iter().sum();
        println!(
            "== one process a host, held {held}: shards owned {owned}, moved {moved}, away from a serving \
             process {total} (by host {serving:?}); ticks with a shard short of a standby and the most such \
             shards, by host {bare:?}"
        );
        assert_eq!(moved, total + ZONE.0 as usize, "held {held}");
        assert_eq!((owned, moved, total), (72, 72, 42), "held {held}");
        let twos = serving.iter().filter(|count| **count == 2).count();
        let ones = serving.iter().filter(|count| **count == 1).count();
        assert_eq!((ones, twos), (18, 12), "held {held}");
        let short = if held { 2 } else { 1 };
        assert!(
            bare.iter()
                .all(|(ticks, most)| *ticks == short && *most <= 3)
        );
    }
}

fn ten(hosts: &[u64], held: bool, threshold: usize, ticks: usize) -> (usize, usize) {
    set_threshold(Some(threshold));
    let mut mesh = Mesh::settled(ZONE);
    set_threshold(None);
    let from = mesh.lab.cell.now_us;
    let mut quiet = Vec::new();
    for &number in hosts {
        let shard = owned(&mesh, number)[0];
        quiet.push((number, shard));
        mesh.hush(number, shard);
        if held {
            mesh.held.insert((number, shard), from);
        }
    }
    mesh.run(ticks);
    let moves = mesh.moves(from);
    let away = |moved: &&(u32, u64, u64, u64)| {
        hosts.contains(&moved.1) && !quiet.contains(&(moved.1, moved.0))
    };
    (moves.len(), moves.iter().filter(away).count())
}

#[test]
fn ten_quiet_or_held_processes_on_ten_hosts_move_nothing_at_three_and_serving_shards_at_eleven() {
    let partition: Vec<u64> = (1..=ZONE.0).filter(|number| number % 3 == 0).collect();
    let spread: Vec<u64> = (1..=10).collect();
    for (name, hosts) in [("one partition", &partition), ("hosts 1 to 10", &spread)] {
        for held in [false, true] {
            for threshold in [SELF_SUSPECT, 11] {
                let (moved, serving) = ten(hosts, held, threshold, 30);
                println!(
                    "== ten processes on {name}, held {held}, threshold {threshold}: moved {moved}, away \
                     from a serving process {serving}"
                );
                let expected = match (threshold, hosts.len() == partition.len() && hosts[0] == 3) {
                    (SELF_SUSPECT, _) => (0, 0),
                    (_, true) => (24, 14),
                    (_, false) => (20, 10),
                };
                assert_eq!((moved, serving), expected, "{name}, held {held}");
            }
        }
    }
}
