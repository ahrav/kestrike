//! The macro of the cases of a fill's arrival in fragments, which `arrival_tests.rs` holds.

/// Opens a tenure over a simulated drive for `$classes` and runs `$body` with a `Local` over it whose pool carries an arrival of `$turn` and `$us`. It stands in a file of its own because `arrival_tests.rs` holds its cases inside a call of the head form's macro: the test selector admits no macro's definition among the tokens of a call, and the cell start scan reads that call's tokens as items only where the call is the file's sole item.
macro_rules! over {
    ($classes:expr, $turn:expr, $us:expr, |$ops:ident, $pool:ident| $body:block) => {
        over!(
            $classes,
            $turn,
            $us,
            (BUFFER_BYTES, false, None),
            |$ops, $pool, _control| $body
        )
    };
    ($classes:expr, $turn:expr, $us:expr, ($buffer:expr, $unlisted:expr, $recovery:expr), |$ops:ident, $pool:ident, $control:ident| $body:block) => {{
        let scratch = Scratch::new();
        let shape = shape($classes, $buffer);
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape.bytes);
        rig.unlisted = $unlisted;
        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()));
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let $control = rig.control().cloned().expect("an attached drive");
        let $pool = pool($classes, $turn, $us);
        let mut $ops = Local::new(&mut rig, &mut tenure, SEED, &shape.classes).unwrap();
        $ops.pool = Some(&$pool);
        $ops.lay(&arena, $recovery).unwrap();
        let out = $body;
        drop($ops);
        stop(&mut rig, tenure).unwrap();
        out
    }};
}
