//! Two ports of one process, each on a card that writes until its own reset, over the made kernel and library
//! that record each page's pin and its end.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use super::burst::Port;
use super::ena::EnaPort;
use super::ena_reset::tests::{Act, Card};
use super::ena_tests::restartable;
use super::env::Environment;
use super::pci_tests::Dir;
use super::pin_tests::{Event, Made};
use super::registration_tests::{Recorder, new_arena, ready};
use crate::exact_child;

const MODULE: &str = "native::owner_pins_tests";
const CHILD: Duration = Duration::from_secs(60);
const PAGE: usize = 2 << 20;
const ON: u16 = 0x0406;
/// The page of each port's queues, which the library frees inside that port's driver stop.
const QUEUES: [usize; 2] = [64 * PAGE, 65 * PAGE];
/// The range that begins the pin: an arena that no case frees.
const ARENA: usize = 80 * PAGE;

struct Two {
    made: Made,
    cards: [Rc<Card>; 2],
    ports: [Option<EnaPort<'static>>; 2],
    _dirs: [Dir; 2],
}

impl Two {
    /// Two started ports of one environment, with a page of queues each and one arena pinned.
    fn new() -> Self {
        let made = Made::new();
        assert_eq!(made.begin(ARENA, PAGE), Ok(true));
        let env = &*Box::leak(Box::new(Environment::detached()));
        let cards = [Rc::new(Card::default()), Rc::new(Card::default())];
        let dirs = [Dir::new(ON, Some(true)), Dir::new(ON, Some(true))];
        let ports = [0, 1].map(|at| {
            let arena = &*Box::leak(Box::new(new_arena()));
            let registration = Box::leak(Box::new(ready(env, arena)));
            assert!(made.library.take(QUEUES[at], PAGE));
            cards[at].started();
            let (library, card) = (made.library.clone(), Rc::clone(&cards[at]));
            let port = restartable(&dirs[at], registration, false, Arc::new(Recorder::new()))
                .numbered(at as u16)
                .sharing(env.registrations())
                .device(Rc::clone(&cards[at]))
                .driver_stop(move |_| {
                    card.driver_stopped();
                    library.free(QUEUES[at], PAGE);
                    0
                });
            Some(port)
        });
        Self {
            made,
            cards,
            ports,
            _dirs: dirs,
        }
    }

    fn port(&mut self, at: usize) -> EnaPort<'static> {
        self.ports[at].take().expect("each port is taken once")
    }
}

/// Whether the kernel's pin of the page at `va` ended.
fn returned(made: &Made, va: usize) -> bool {
    made.journal.events().contains(&Event::Unpin(va, PAGE))
}

#[test]
fn a_port_s_stop_returns_no_page_of_a_port_whose_reset_is_not_shown() {
    let id = format!("{MODULE}::a_port_s_stop_returns_no_page_of_a_port_whose_reset_is_not_shown");
    exact_child::run(&id, CHILD, || {
        let mut two = Two::new();
        two.cards[0].resets.set(false);
        let (mut lost, mut other) = (two.port(0), two.port(1));
        assert!(Port::stop(&mut lost).is_err());
        assert!(
            two.cards[0].writes() && !returned(&two.made, QUEUES[0]),
            "premise: the lost port's card writes, and its page is held"
        );
        assert!(Port::stop(&mut other).is_ok());
        assert!(
            !two.cards[1].writes(),
            "premise: the other port's reset is shown"
        );
        assert!(
            !returned(&two.made, QUEUES[0]),
            "the page of a card that still writes went to the kernel at the other port's stop"
        );
    });
}

#[test]
fn a_port_s_stop_returns_no_page_of_a_port_between_its_driver_s_stop_and_its_reset() {
    let id = format!(
        "{MODULE}::a_port_s_stop_returns_no_page_of_a_port_between_its_driver_s_stop_and_its_reset"
    );
    exact_child::run(&id, CHILD, || {
        let mut two = Two::new();
        let (mut stopping, mut other) = (two.port(0), Some(two.port(1)));
        let seen = Rc::new(std::cell::Cell::new(None));
        let (made, noted) = (two.made.clone(), Rc::clone(&seen));
        *two.cards[0].observer.borrow_mut() = Some(Box::new(move |act| {
            if matches!(act, Act::Control(_))
                && let Some(mut other) = other.take()
            {
                assert!(Port::stop(&mut other).is_ok());
                noted.set(Some(returned(&made, QUEUES[0])));
            }
        }));
        assert!(Port::stop(&mut stopping).is_ok());
        assert_eq!(
            seen.get(),
            Some(false),
            "ahead of the first card's reset the other port's stop returns no page of the first port"
        );
        assert_eq!(
            [0, 1].map(|at| returned(&two.made, QUEUES[at])),
            [true, true],
            "each page goes back behind both resets"
        );
    });
}
