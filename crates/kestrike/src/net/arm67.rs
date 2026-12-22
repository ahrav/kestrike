use std::cell::Cell;

thread_local! {
    static STATE: Cell<u8> = const { Cell::new(0) };
}

#[cold]
#[inline(never)]
fn load() -> u8 {
    let on = std::env::var("DOSE67").is_ok_and(|text| text == "1");
    let state = if on { 2 } else { 1 };
    STATE.set(state);
    println!("DOSE67 client={}", u8::from(on));
    state
}

/// Each thread reads `DOSE67` on its first call. A value of `1` enables `arm22::pollute` and `arm27::ahead` on that call and every later call on the thread.
#[inline]
pub(crate) fn ahead_client() {
    let mut state = STATE.get();
    if state == 0 {
        state = load();
    }
    if state == 2 {
        super::arm22::pollute();
        super::arm27::ahead();
    }
}
