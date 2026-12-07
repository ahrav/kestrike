//! Each bit identifies a byte: the low sixteen bits belong to the tag, the high sixteen to the expected value.

pub const TAG_LEN: usize = 16;
pub const INPUTS: [&str; 2] = ["tag", "expected"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dependency(u32);

pub const FULL: Dependency = Dependency(u32::MAX);
pub const NONE: Dependency = Dependency(0);

impl Dependency {
    /// Pairs are ordered by input and then byte offset.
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

/// `Immediate` sign-extends from 128 bits. `Pattern` supplies bytes least significant first and zero-extends beyond the slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mask<'a> {
    Immediate(i128),
    Pattern(&'a [u8]),
}

pub fn masked(values: &[Dependency], constant: Mask<'_>, fixed: u8) -> Vec<Dependency> {
    let immediate;
    let (bytes, extension) = match constant {
        Mask::Immediate(n) => {
            immediate = n.to_le_bytes();
            (immediate.as_slice(), if n < 0 { 0xff } else { 0 })
        }
        Mask::Pattern(bytes) => (bytes, 0),
    };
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
        let mut offsets = depends
            .pairs()
            .filter_map(|(input, at)| (input == i).then_some(at))
            .peekable();
        let mut runs = Vec::new();
        while let Some(first) = offsets.next() {
            let mut last = first;
            while let Some(next) = offsets.next_if(|&at| at == last + 1) {
                last = next;
            }
            runs.push(if first == last {
                first.to_string()
            } else {
                format!("{first}-{last}")
            });
        }
        if !runs.is_empty() {
            inputs.push(format!("{name}[{}]", runs.join(",")));
        }
    }
    inputs.join(" ")
}
