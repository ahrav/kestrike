pub(crate) const BOOTS: usize = 2;
pub(crate) const OF_A_KIND: usize = 10;
pub(crate) const SPAN_US: u64 = 10_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Stop,
    End,
    Loss,
}

impl Kind {
    pub(crate) const ALL: [Self; 3] = [Self::Stop, Self::End, Self::Loss];

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::End => "end",
            Self::Loss => "loss",
        }
    }
}
