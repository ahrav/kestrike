//! Response-buffer capacity limits read admission in `Seats`.

use super::*;

const LARGE: u64 = 8 << 20;
const SMALL: u64 = 1_024;

fn seats() -> Seats {
    let shape = ReadShape {
        chunk_len: 16_384,
        response_buffer_len: 32_768,
        response_buffers: 256,
        response_free: 256,
        max_transfer: 262_144,
        header_max: 4_096,
        read_ops: 68,
        read_live: 0,
        read_ahead: 7,
        read_windows: 2,
        record_commands: u32::MAX,
        get_bytes: Some(u64::MAX),
    };
    Seats::new(&shape, 68, 68)
}

fn waiter(slot: u16) -> RequestId {
    RequestId::from_wire(u64::from(slot) << 48 | 1)
}

#[test]
fn the_nine_buffers_of_a_released_large_read_seat_the_large_get_that_waits_and_leave_a_small_one_none()
 {
    let mut seats = seats();
    for slot in 0..28 {
        let (cost, fits) = seats.asks(LARGE, false);
        assert_eq!((cost.buffers, fits), (9, true), "large read {slot}");
        seats.take(slot, cost);
    }
    let (cost, fits) = seats.asks(LARGE, false);
    assert_eq!(
        (seats.out.2, cost.buffers, fits),
        (252, 9, false),
        "a 29th large read finds four buffers free of the nine it holds"
    );
    assert!(seats.wait(waiter(28), LARGE, None));
    for slot in 29..33 {
        let (cost, fits) = seats.asks(SMALL, false);
        assert_eq!((cost.buffers, fits), (1, true), "small read {slot}");
        seats.take(slot, cost);
    }
    let (_, fits) = seats.asks(SMALL, false);
    assert_eq!(
        (seats.out.2, fits),
        (256, false),
        "a fifth small read finds no buffer"
    );
    assert!(seats.wait(waiter(33), SMALL, None));
    seats.give(0);
    let (large, small) = (seats.cost(LARGE), seats.cost(SMALL));
    assert_eq!(
        (seats.out.2, seats.fits(large), seats.fits(small)),
        (247, true, true),
        "the released read's nine buffers fit either GET that waits; a small one seated first would leave the \
         large one eight"
    );
    seats.take(28, large);
    assert_eq!(
        (seats.out.0, seats.out.2, seats.fits(small)),
        (32, 256, false),
        "the large GET holds the nine, and the small one waits on"
    );
}
