//! What an owner runs its attached volume under, read from that volume.

use std::fmt;

use super::super::device::{Disk, PoolKind};
use super::super::os::Platform;
use super::attach::Volume;

/// The counts and sizes an attached volume runs under. The driver can keep fewer commands than the plan asked, and
/// the attach then lowers the plan's counts, so these are read from the volume and can lie below the plan's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(any(test, feature = "measure"), derive(serde::Serialize))]
pub struct RunBounds {
    pub queue_pairs: u32,
    pub table_depth: u32,
    pub read_ops: u32,
    pub read_commands: u32,
    pub read_ahead: u8,
    pub metadata_commands: u32,
    pub write_commands: u32,
    /// `u32::MAX` where no bound was set.
    pub open_writes: u32,
    pub write_join: u32,
    pub buffer_bytes: u32,
    pub read_buffers: u32,
    pub write_buffers: u32,
    pub maintenance_buffers: u32,
    pub submit_burst: u32,
    pub terminal_burst: u32,
    pub validate_bytes: usize,
    /// The events one poll of the owner may push.
    pub events: usize,
}

/// One JSON object on one line, a member for each field under the field's name.
impl fmt::Display for RunBounds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            queue_pairs,
            table_depth,
            read_ops,
            read_commands,
            read_ahead,
            metadata_commands,
            write_commands,
            open_writes,
            write_join,
            buffer_bytes,
            read_buffers,
            write_buffers,
            maintenance_buffers,
            submit_burst,
            terminal_burst,
            validate_bytes,
            events,
        } = self;
        write!(
            f,
            "{{\"queue_pairs\":{queue_pairs},\"table_depth\":{table_depth},\"read_ops\":{read_ops},\
             \"read_commands\":{read_commands},\"read_ahead\":{read_ahead},\
             \"metadata_commands\":{metadata_commands},\"write_commands\":{write_commands},\
             \"open_writes\":{open_writes},\"write_join\":{write_join},\"buffer_bytes\":{buffer_bytes},\
             \"read_buffers\":{read_buffers},\"write_buffers\":{write_buffers},\
             \"maintenance_buffers\":{maintenance_buffers},\"submit_burst\":{submit_burst},\
             \"terminal_burst\":{terminal_burst},\"validate_bytes\":{validate_bytes},\"events\":{events}}}"
        )
    }
}

impl<P: Platform, D: Disk> Volume<'_, '_, P, D> {
    pub fn run_bounds(&self) -> RunBounds {
        let (reads, storage) = (self.read_shape(), self.storage);
        let pool = |kind| self.arena.config().pool(kind);
        let queue = self.attach_facts().and_then(|facts| facts.identify.queue());
        RunBounds {
            queue_pairs: queue.map_or(1, |queue| queue.pairs),
            table_depth: self.tokens.len() as u32,
            read_ops: reads.read_ops,
            read_commands: storage.read_commands,
            read_ahead: reads.read_ahead,
            metadata_commands: storage.metadata_commands,
            write_commands: self.write_commands,
            open_writes: self.open_writes,
            write_join: storage.write_join,
            buffer_bytes: pool(PoolKind::ReceiveWrite).buffer_len,
            read_buffers: pool(PoolKind::ReadResponse).count,
            write_buffers: pool(PoolKind::ReceiveWrite).count,
            maintenance_buffers: pool(PoolKind::Maintenance).count,
            submit_burst: self.tick.submit_burst,
            terminal_burst: self.tick.terminal_burst,
            validate_bytes: self.tick.validate_bytes,
            events: crate::net::tick_events(&reads),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::RunBounds;

    #[test]
    fn the_bounds_print_each_member_under_its_own_name_in_one_json_object() {
        let bounds = RunBounds {
            queue_pairs: 1,
            table_depth: 2,
            read_ops: 3,
            read_commands: 4,
            read_ahead: 5,
            metadata_commands: 6,
            write_commands: 7,
            open_writes: 8,
            write_join: 9,
            buffer_bytes: 10,
            read_buffers: 11,
            write_buffers: 12,
            maintenance_buffers: 13,
            submit_burst: 14,
            terminal_burst: 15,
            validate_bytes: 16,
            events: 17,
        };
        let members = "{\"queue_pairs\":1,\"table_depth\":2,\"read_ops\":3,\"read_commands\":4,\
                       \"read_ahead\":5,\"metadata_commands\":6,\"write_commands\":7,\"open_writes\":8,\
                       \"write_join\":9,\"buffer_bytes\":10,\"read_buffers\":11,\"write_buffers\":12,\
                       \"maintenance_buffers\":13,\"submit_burst\":14,\"terminal_burst\":15,\
                       \"validate_bytes\":16,\"events\":17}";
        assert_eq!(bounds.to_string(), members);
        let read: serde_json::Value = serde_json::from_str(members).expect("one JSON object");
        assert_eq!(serde_json::json!(bounds), read);
    }
}
