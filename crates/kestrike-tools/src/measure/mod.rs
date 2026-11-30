//! The module reads workload files and generates a tape for one measured run.

macro_rules! accessors {
    (copied { $($name:ident: $type:ty),* $(,)? } borrowed { $($by:ident: $view:ty),* $(,)? }) => {
        $(pub fn $name(&self) -> $type { self.$name })*
        $(pub fn $by(&self) -> &$view { &self.$by })*
    };
}

pub mod reader;
pub mod sha256;
pub mod tape;
pub mod workload;
