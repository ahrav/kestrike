use super::outside_flash::{Flash, Geometry, ask, metadata_pages, read, released, start, wrote};
use super::seeded::SplitMix64;

fn disk(logical_pages: u64, spare_thousandths: u32, sorts_moved: bool) -> Flash {
    Flash::new(
        logical_pages,
        Geometry {
            block_pages: 64,
            spare_thousandths,
            deallocates: false,
            sorts_moved,
        },
    )
}

/// The write amplification of a greedy cleaner under uniform overwrites at `over` physical pages a logical page, `over / (over + W(-over * e^-over))` with Lambert's W on its principal branch (Desnoyers 2014). The bisection uses that `w * e^w` rises on -1..0.
fn closed_form(over: f64) -> f64 {
    let target = -over * (-over).exp();
    let (mut low, mut high) = (-1.0f64, 0.0f64);
    for _ in 0..80 {
        let middle = (low + high) / 2.0;
        match middle * middle.exp() < target {
            true => low = middle,
            false => high = middle,
        }
    }
    over / (over + low)
}

#[test]
fn a_span_overwritten_in_sequence_is_erased_with_no_page_moved() {
    for sorts_moved in [false, true] {
        let pages = 8192u32;
        let mut flash = disk(u64::from(pages), 70, sorts_moved);
        for _ in 0..8 {
            (0..pages).for_each(|page| flash.write(page));
        }
        flash.check();
        let counts = flash.programmed();
        assert_eq!((counts.host, counts.moved), (8 * u64::from(pages), 0));
        assert_eq!(counts.mapped, u64::from(pages));
        assert!(counts.erased >= 6 * u64::from(pages) / 64, "{counts:?}");
    }
}

#[test]
fn uniform_overwrites_read_the_closed_form_of_a_greedy_cleaner() {
    let pages = 1024 * 64u64;
    for (spare, sorts_moved) in [(70, true), (280, true), (70, false), (280, false)] {
        let mut flash = disk(pages, spare, sorts_moved);
        let mut draws = SplitMix64::new(u64::from(spare));
        (0..pages as u32).for_each(|page| flash.write(page));
        for _ in 0..12 * pages {
            flash.write((draws.next_u64() % pages) as u32);
        }
        let warm = flash.programmed();
        for _ in 0..12 * pages {
            flash.write((draws.next_u64() % pages) as u32);
        }
        flash.check();
        let counts = flash.programmed();
        let factor = 1.0 + (counts.moved - warm.moved) as f64 / (counts.host - warm.host) as f64;
        let closed = closed_form(flash.over());
        println!(
            "FLASH uniform spare={spare} sorts={sorts_moved} over={:.4} factor={factor:.3} closed={closed:.3}",
            flash.over()
        );
        assert!((factor / closed - 1.0).abs() < 0.15, "{factor} {closed}");
    }
    let (narrow, wide) = (closed_form(1.07), closed_form(1.28));
    assert!(
        (narrow - 7.84).abs() < 0.05 && (wide - 2.48).abs() < 0.05,
        "{narrow} {wide}"
    );
}

#[test]
fn a_deallocated_page_is_unmapped_once_and_leaves_its_block_with_less_to_move() {
    let pages = 4096u32;
    let run = |deallocate: bool| {
        let mut flash = disk(u64::from(pages), 70, true);
        let mut draws = SplitMix64::new(5);
        (0..pages).for_each(|page| flash.write(page));
        if deallocate {
            for _ in 0..2 {
                let odd = (0..pages).filter(|page| page % 2 == 1);
                odd.for_each(|page| flash.deallocate(page));
            }
        }
        for _ in 0..40 * pages {
            flash.write((draws.next_u64() % u64::from(pages / 2)) as u32 * 2);
        }
        flash.check();
        flash.programmed()
    };
    let (kept, dropped) = (run(false), run(true));
    assert_eq!((kept.deallocated, kept.mapped), (0, u64::from(pages)));
    assert_eq!(
        (dropped.deallocated, dropped.mapped),
        (u64::from(pages / 2), u64::from(pages / 2))
    );
    assert_eq!(kept.host, dropped.host);
    assert!(dropped.moved * 4 < kept.moved, "{kept:?} {dropped:?}");
}

#[test]
fn a_released_extent_is_deallocated_ahead_of_the_next_write_in_the_models_that_deallocate() {
    ask("64/70/1/1,64/70/0/1");
    start(4096 * 4096, 16 * 4096);
    wrote(16 * 4096, 48 * 4096);
    released(8, 8);
    released(100, 4);
    wrote(4096, 3 * 4096 + 1);
    assert_eq!(metadata_pages(), 3);
    wrote(24 * 4096 + 1, 26 * 4096 - 1);
    let [(first, over, drops), (second, _, keeps)] = read()[..] else {
        panic!("two models");
    };
    assert!(first.deallocates && !second.deallocates);
    assert!((over - 69.0 / (4080.0 / 64.0)).abs() < 1e-9, "{over}");
    assert_eq!((drops.host, keeps.host), (34, 34));
    assert_eq!((drops.deallocated, drops.mapped), (8, 26));
    assert_eq!((keeps.deallocated, keeps.mapped), (0, 32));
    start(4096 * 4096, 0);
    released(0, 1);
    wrote(0, 4096);
    assert!(read().is_empty());
    assert_eq!(metadata_pages(), 0);
}
