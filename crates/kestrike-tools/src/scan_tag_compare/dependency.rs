//! Each bit identifies a byte: the low sixteen bits belong to the tag, the high sixteen to the expected value.

pub const TAG_LEN: usize = 16;
pub const INPUTS: [&str; 2] = ["tag", "expected"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dependency(u32);

pub const FULL: Dependency = Dependency(u32::MAX);
pub const NONE: Dependency = Dependency(0);

impl Dependency {
    pub fn pairs(self) -> impl Iterator<Item = (usize, usize)> {
        (0..u32::BITS as usize)
            .filter(move |&bit| self.0 & (1 << bit) != 0)
            .map(|bit| (bit / TAG_LEN, bit % TAG_LEN))
    }

    pub fn byte(input: usize, at: usize) -> Option<Self> {
        (input < INPUTS.len() && at < TAG_LEN).then(|| Self(1 << (input * TAG_LEN + at)))
    }
}

pub fn union(values: &[Dependency]) -> Dependency {
    Dependency(values.iter().fold(0, |bits, value| bits | value.0))
}

/// The least significant mask byte applies to the first value. Wider lists use the sign extension of the constant.
pub fn masked(values: &[Dependency], constant: i128, fixed: u8) -> Vec<Dependency> {
    let bytes = constant.to_le_bytes();
    let extension = if constant < 0 { 0xff } else { 0 };
    values
        .iter()
        .enumerate()
        .map(|(i, value)| {
            if bytes.get(i).copied().unwrap_or(extension) == fixed {
                NONE
            } else {
                *value
            }
        })
        .collect()
}

pub fn describe(depends: Dependency) -> String {
    let mut inputs = Vec::new();
    for (i, name) in INPUTS.iter().enumerate() {
        let present = |at| depends.0 & (1u32 << (i * TAG_LEN + at)) != 0u32;
        let mut runs = Vec::new();
        let mut at = 0;
        while at < TAG_LEN {
            let first = at;
            at += 1;
            if present(first) {
                while at < TAG_LEN && present(at) {
                    at += 1;
                }
                if at == first + 1 {
                    runs.push(first.to_string());
                } else {
                    runs.push(format!("{first}-{}", at - 1));
                }
            }
        }
        if !runs.is_empty() {
            inputs.push(format!("{name}[{}]", runs.join(",")));
        }
    }
    inputs.join(" ")
}
