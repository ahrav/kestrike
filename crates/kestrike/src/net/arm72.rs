use std::sync::OnceLock;

fn number(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

pub(crate) fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("LOAD72").as_deref() {
        Ok("tree") => 1,
        Ok("carried") => 2,
        Ok("") | Err(_) => 0,
        Ok(other) => panic!("a load {other}"),
    })
}

pub(crate) fn run_bits() -> u32 {
    static BITS: OnceLock<u32> = OnceLock::new();
    *BITS.get_or_init(|| number("RUNBITS72", 12) as u32)
}

pub(crate) fn grown(slots: usize) -> usize {
    let percent = number("SLOTS72", 100) as usize;
    if super::arm70::keys() == 0 || percent == 100 {
        return slots;
    }
    (slots * percent / 100).next_multiple_of(4)
}

pub(crate) fn successor(
    mut storage: crate::storage::Storage<crate::storage::owner_fixture::TestPlatform>,
) -> crate::storage::Storage<crate::storage::owner_fixture::TestPlatform> {
    if mode() == 1 {
        let k0 = number("PAIR72", 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x6b65_7374_7269_6b65;
        let k1 = number("PAIR72", 1).wrapping_mul(0xBF58_476D_1CE4_E5B9) ^ 0x6f75_7473_6964_6522;
        storage.install_hasher(crate::index::KeyHasher::with_key_pair(k0, k1));
    }
    storage
}

#[derive(Default)]
pub(crate) struct Count {
    pub(crate) keys: u64,
    pub(crate) found: u64,
    pub(crate) inside: u64,
    pub(crate) outside: u64,
    pub(crate) first_line: u64,
    pub(crate) second_line: u64,
    pub(crate) hops: [u64; 4],
    pub(crate) twins: u64,
    pub(crate) pairs: [u64; 14],
    pub(crate) free_window: u64,
}

pub(crate) fn report(state: &str, shape: [usize; 4], count: &Count) {
    println!(
        "COUNT72 state={state} slots={} base_buckets={} overflow_buckets={} depth={} keys={} found={} inside={} outside={} first_line={} second_line={} hop0={} hop1={} hop2={} hop3={} twins_ahead={} run_bits={} free_window={}",
        shape[0],
        shape[1],
        shape[2],
        shape[3],
        count.keys,
        count.found,
        count.inside,
        count.outside,
        count.first_line,
        count.second_line,
        count.hops[0],
        count.hops[1],
        count.hops[2],
        count.hops[3],
        count.twins,
        run_bits(),
        count.free_window,
    );
    let pairs: Vec<String> = count.pairs.iter().map(u64::to_string).collect();
    println!("COUNT72P state={state} pairs={}", pairs.join(","));
}

pub(crate) fn replace() -> u64 {
    number("REPLACE72", 0)
}

pub(crate) fn age() -> u64 {
    number("AGE72", 0)
}

pub(crate) fn maintains() -> u64 {
    number("MAINTAINS72", 4)
}
