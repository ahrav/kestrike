//! `Volume` has 64-byte alignment. Each designated read-path field fits within its assigned cache line (0 to 5), and `authority` starts at byte 384.

use std::mem::{align_of, offset_of, size_of};

use super::Volume;
use super::authority::ServingAuthority;
use crate::storage::device::sim::SimDisk;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{CommandTable, Disk, EngineBudget, SpdkDisk};

const LINE: usize = 64;

const READ_PATH_LINES: usize = 6;

/// `_field` lets the compiler infer `F` from a field projection.
fn size_of_field<T, F>(_field: fn(&T) -> &F) -> usize {
    size_of::<F>()
}

macro_rules! lines {
    ($disk:ty, $field:ident) => {{
        let start = offset_of!(Volume<'static, 'static, TestPlatform, $disk>, $field);
        let len =
            size_of_field(|volume: &Volume<'static, 'static, TestPlatform, $disk>| &volume.$field);
        (start / LINE, (start + len - 1) / LINE)
    }};
}

macro_rules! start {
    ($disk:ty, $field:ident) => {
        offset_of!(Volume<'static, 'static, TestPlatform, $disk>, $field)
    };
}

fn assert_read_path_lines<D: Disk + 'static>() {
    let placed = [
        ("storage", lines!(D, storage), 0),
        ("next_deadline", lines!(D, next_deadline), 0),
        ("descriptor", lines!(D, descriptor), 0),
        ("read_windows", lines!(D, read_windows), 0),
        ("max_chunks", lines!(D, max_chunks), 0),
        ("max_units", lines!(D, max_units), 0),
        ("header_max", lines!(D, header_max), 0),
        ("read_commands", lines!(D, read_commands), 0),
        ("read_free", lines!(D, read_free), 0),
        ("cursor", lines!(D, cursor), 0),
        ("waiting_cursor", lines!(D, waiting_cursor), 0),
        ("closed", lines!(D, closed), 0),
        ("lost", lines!(D, lost), 0),
        ("armed", lines!(D, armed), 0),
        ("quiesced", lines!(D, quiesced), 0),
        ("read_ahead", lines!(D, read_ahead), 0),
        ("reads", lines!(D, reads), 1),
        ("session", lines!(D, session), 1),
        ("tick", lines!(D, tick), 2),
        ("scratch", lines!(D, scratch), 2),
        ("ready", lines!(D, ready), 2),
        ("waiting", lines!(D, waiting), 3),
        ("tokens", lines!(D, tokens), 3),
        ("crc", lines!(D, crc), 4),
        ("crcs", lines!(D, crcs), 4),
        ("window_crcs", lines!(D, window_crcs), 5),
        ("record", lines!(D, record), 5),
        ("write_ends", lines!(D, write_ends), 5),
        ("journal_words", lines!(D, journal_words), 5),
        ("write_max", lines!(D, write_max), 5),
        ("write_commands", lines!(D, write_commands), 5),
        ("write_held", lines!(D, write_held), 5),
        ("unwound_writes", lines!(D, unwound_writes), 5),
    ];
    for (field, lines, line) in placed {
        assert_eq!(lines, (line, line), "{field} stands whole on line {line}");
    }
    assert_eq!(
        align_of::<Volume<'static, 'static, TestPlatform, D>>(),
        LINE,
        "the volume starts on a line"
    );
    let behind = [
        ("authority", start!(D, authority)),
        ("report", start!(D, report)),
        ("recovery", start!(D, recovery)),
        ("metadata", start!(D, metadata)),
        ("table", start!(D, table)),
        ("recovery_io", start!(D, recovery_io)),
        ("clock", start!(D, clock)),
        ("writes", start!(D, writes)),
        ("arena", start!(D, arena)),
        ("budget", start!(D, budget)),
    ];
    for (field, start) in behind {
        assert!(
            start >= READ_PATH_LINES * LINE,
            "{field} at byte {start} stands behind the read path's lines"
        );
    }
    assert_eq!(
        start!(D, authority),
        READ_PATH_LINES * LINE,
        "the serving authority starts the line after the read path's"
    );
    assert_eq!(
        start!(D, table),
        READ_PATH_LINES * LINE + size_of::<ServingAuthority>(),
        "the command table follows the authority"
    );
    let production_end = start!(D, budget) + size_of::<EngineBudget>();
    let test_only = [
        ("bound", start!(D, bound)),
        ("minted", start!(D, minted)),
        ("bound_overflow", start!(D, bound_overflow)),
        ("minted_overflow", start!(D, minted_overflow)),
    ];
    for (field, start) in test_only {
        assert!(
            start >= production_end,
            "the test-only {field} at byte {start} follows every production field"
        );
    }
}

/// Holding the read path's fields on six fixed lines ahead of the owners keeps their placement fixed when an owner behind them changes size, as the two command table sizes show.
#[test]
fn the_read_path_fields_stand_whole_on_the_first_six_lines_of_a_line_aligned_volume() {
    assert_ne!(
        size_of::<CommandTable<'static, SimDisk>>(),
        size_of::<CommandTable<'static, SpdkDisk<'static>>>(),
        "the two disks give command tables of two sizes"
    );
    assert_read_path_lines::<SimDisk>();
    assert_read_path_lines::<SpdkDisk<'static>>();
}
