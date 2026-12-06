pub const KINDS: [(&str, &str); 13] = [
    (
        concat!(
            "fn inside_assert() {\n    let g = spawn_quiet();\n    assert!(c.status().success());\n}\n",
            "fn inside_other() {\n    let g = spawn_quiet();\n    m!(c.spawn());\n}\n",
            "fn beside() {\n    let g = spawn_quiet();\n    let s = c.status();\n    assert!(s.is_ok());\n}\n",
            "fn in_vec() {\n    let g = spawn_quiet();\n    let v = vec![Command::status(&mut c)];\n}\n",
            "fn closure_in_macro() {\n    let g = spawn_quiet();\n    m!(x, || c.output());\n}\n",
            "#[case(c.status())]\nfn attribute() {}\n",
            "#[cfg_attr(x, m(libc::fork()))]\nfn conditional() {}\n",
        ),
        "3|.status(), 7|.spawn(), 11|.status()|g, 16|status, 20|.output(), 22|.status(), 24|fork",
    ),
    (
        concat!(
            "fn shapes() {\n    m!(<Command>::spawn(&mut c));\n    m!(std::process::Command::output(&mut c));\n    m!(libc::system(line), libc::clone(f), libc::daemon(0, 0));\n    m!(use libc::{fork}; use libc::*;);\n    m!(use std::process::Command as Run; use libc as c;);\n    m!(type Run = Command;);\n    m!(fork(), wordexp(w), SYS_clone3);\n    m!(spawn_quiet());\n    include!(\"rows.rs\");\n    m!(extern \"C\" { fn system(line: *const c_char) -> c_int; });\n}\n",
            "fn omitted() {\n    m!(std::thread::spawn(f));\n    m!(c.status(x), c.spawn);\n    call!(command, spawn);\n    m!(Command, libc, system(line), status::Code);\n}\n",
            "macro_rules! run {\n    ($c:expr, $m:ident) => {\n        $c.$m()\n    };\n}\n",
        ),
        "2|spawn, 3|output, 4|libc::system, 4|libc::clone, 4|libc::daemon, 5|libc::{, 5|fork, 5|libc::*, 6|Command as, 6|libc as, 7|type Command, 8|fork, 8|wordexp, 8|SYS_clone3, 9|spawn_quiet, 10|include!, 11|system",
    ),
    (
        concat!(
            "fn inner_block() {\n    {\n        let g = spawn_quiet();\n        c.status();\n    }\n    c.output();\n}\n",
            "fn other_helper() {\n    let g = quiet();\n    c.status();\n}\n",
            "fn two_guards() {\n    let g = spawn_quiet();\n    let h = spawn_quiet();\n    c.status();\n    drop(h);\n    c.output();\n    drop(g);\n    c.spawn();\n}\n",
            "fn one_branch(ready: bool) {\n    if ready {\n        let g = spawn_quiet();\n    }\n    c.status();\n}\n",
            "fn second_inner() {\n    let g = spawn_quiet();\n    {\n        let h = spawn_quiet();\n    }\n    c.status();\n}\n",
            "fn shadowed() {\n    let g = spawn_quiet();\n    let g = 1;\n    c.status();\n}\n",
        ),
        "4|.status()|g, 6|.output(), 10|.status(), 15|.status()|h, 17|.output()|g, 19|.spawn(), 25|.status(), 32|.status()|g, 37|.status()",
    ),
    (
        concat!(
            "fn argument() {\n    let g = spawn_quiet();\n    unsafe { libc::system(finish(g)) };\n}\n",
            "fn assignment() {\n    let g = spawn_quiet();\n    codes[c.status()] = finish(g);\n}\n",
            "fn moved() {\n    let g = spawn_quiet();\n    let released = g;\n    c.status();\n}\n",
            "fn tuple() {\n    let g = spawn_quiet();\n    drop((g,));\n    c.status();\n}\n",
            "fn qualified() {\n    let g = spawn_quiet();\n    std::mem::drop(g);\n    c.status();\n}\n",
            "fn passed() {\n    let g = spawn_quiet();\n    release(g);\n    c.status();\n}\n",
            "fn assigned() {\n    let g = spawn_quiet();\n    g = other();\n    c.status();\n}\n",
            "fn closure_drops() {\n    let g = spawn_quiet();\n    let f = || drop(g);\n    c.status();\n}\n",
            "fn label() {\n    let g = spawn_quiet();\n    'g: loop {\n        c.status();\n        break 'g;\n    }\n}\n",
            "fn in_macro() {\n    let g = spawn_quiet();\n    println!(\"{}\", g.len());\n    c.status();\n}\n",
            "fn other_name() {\n    let g = spawn_quiet();\n    drop(gg);\n    c.status();\n}\n",
            "fn inner_guard() {\n    let g = spawn_quiet();\n    {\n        drop(g);\n        let h = spawn_quiet();\n        c.status();\n    }\n}\n",
            "fn two_named() {\n    let g = spawn_quiet();\n    let h = spawn_quiet();\n    consume(h, c.status());\n}\n",
            "fn nested_body() {\n    let g = spawn_quiet();\n    consume(g, || {\n        let h = spawn_quiet();\n        c.output();\n    });\n}\n",
        ),
        "3|libc::system, 7|.status(), 12|.status(), 17|.status(), 22|.status(), 27|.status(), 32|.status(), 37|.status(), 42|.status(), 49|.status(), 54|.status()|g, 61|.status(), 67|.status(), 73|.output()|h",
    ),
    (
        concat!(
            "fn typed() {\n    let g: Quiet = spawn_quiet();\n    c.status();\n}\n",
            "fn mutable() {\n    let mut g = spawn_quiet();\n    c.status();\n}\n",
            "fn parenthesized() {\n    let (g) = spawn_quiet();\n    c.status();\n}\n",
            "fn attributed() {\n    #[cfg(test)]\n    let g = spawn_quiet();\n    c.status();\n}\n",
            "fn documented() {\n    #[doc = \"held\"]\n    let g = spawn_quiet();\n    c.status();\n}\n",
            "fn non_ascii() {\n    let gé = spawn_quiet();\n    c.status();\n}\n",
            "fn diverging() {\n    let g = spawn_quiet() else { return };\n    c.status();\n}\n",
            "fn bare() {\n    spawn_quiet();\n    c.status();\n}\n",
            "fn argument() {\n    let g = spawn_quiet(1);\n    c.status();\n}\n",
            "fn wrapped() {\n    let g = (spawn_quiet)();\n    c.status();\n}\n",
            "fn reference() {\n    let ref g = spawn_quiet();\n    c.status();\n}\n",
            "fn bound() {\n    let g @ _ = spawn_quiet();\n    c.status();\n}\n",
            "fn path() {\n    let g = super::binding::spawn_quiet();\n    c.status();\n}\n",
        ),
        "3|.status(), 7|.status(), 11|.status(), 16|.status(), 21|.status(), 25|.status(), 29|.status(), 33|.status(), 37|.status(), 40|spawn_quiet, 41|.status(), 45|.status(), 49|.status(), 53|.status()|g",
    ),
    (
        concat!(
            "pub(crate) fn spawn_quiet() -> MutexGuard<'static, u32> {\n    bind::fixture::spawn_quiet()\n}\n",
            "mod other {\n    fn spawn_quiet() -> Quiet {\n        quiet()\n    }\n}\n",
            "static spawn_quiet: u8 = 0;\n",
            "fn parameter(spawn_quiet: u8) {}\n",
            "fn local() {\n    fn spawn_quiet() {}\n    let spawn_quiet = || ();\n    let g = spawn_quiet;\n}\n",
            "fn called() -> Quiet {\n    super::spawn_quiet()\n}\n",
            "fn method() {\n    let g = held.spawn_quiet();\n}\n",
            "use super::binding::spawn_quiet as quiet;\n",
            "use super::spawn_quiet::*;\n",
            "use super::binding::{moved, spawn_quiet};\n",
            "mod forwards {\n    fn spawn_quiet() -> Quiet {\n        crate::bind::fixture::spawn_quiet()\n    }\n}\n",
            "fn local_forward() {\n    fn spawn_quiet() -> Quiet {\n        bind::fixture::spawn_quiet()\n    }\n}\n",
        ),
        "5|spawn_quiet, 9|spawn_quiet, 10|spawn_quiet, 12|spawn_quiet, 13|spawn_quiet, 14|spawn_quiet, 20|spawn_quiet, 22|spawn_quiet, 23|spawn_quiet, 26|spawn_quiet, 31|spawn_quiet",
    ),
    (
        concat!(
            "fn stored() -> impl FnOnce() {\n    let g = spawn_quiet();\n    let run = move || c.status();\n    run\n}\n",
            "fn called_under() {\n    let g = spawn_quiet();\n    let run = || c.status();\n    run();\n}\n",
            "fn closure_binds() {\n    let run = || {\n        let g = spawn_quiet();\n        c.status();\n    };\n    run();\n}\n",
            "fn escaping() -> impl Future<Output = ()> {\n    let g = spawn_quiet();\n    async move {\n        c.status();\n    }\n}\n",
            "fn closure_future() -> impl FnOnce() -> F {\n    || {\n        let g = spawn_quiet();\n        async move { c.status() }\n    }\n}\n",
            "fn by_name() {\n    let g = spawn_quiet();\n    run(start);\n}\n",
            "fn start() {\n    c.status();\n}\n",
            "fn signatures() {\n    let g = spawn_quiet();\n    fn angle() -> Buf<{ 4 }> {\n        c.spawn();\n    }\n    fn typed() -> ty! {} {\n        c.output();\n    }\n    fn pointers(_: [fn(); 1]) {\n        c.status();\n    }\n}\n",
            "fn labeled() {\n    let g = spawn_quiet();\n    let f = 'out: { break 'out || c.spawn() };\n}\n",
            "fn or_parameter() {\n    let g = spawn_quiet();\n    let f = |(Mode::A | Mode::B): Mode| c.spawn();\n}\n",
            "fn braced_macro() -> impl FnOnce() {\n    let g = spawn_quiet();\n    m! {}\n    || c.status()\n}\n",
            "fn rules() -> impl FnOnce() {\n    let g = spawn_quiet();\n    macro_rules! m {\n        () => {};\n    }\n    || c.status()\n}\n",
            "fn impl_method() {\n    let g = spawn_quiet();\n    impl L {\n        fn f() {\n            c.status();\n        }\n    }\n}\n",
            "fn trait_method() {\n    let g = spawn_quiet();\n    trait T {\n        fn f() {\n            c.output();\n        }\n    }\n}\n",
            "fn casts() {\n    let g = spawn_quiet();\n    let f = || x as &'a Pair<A, B> == c.status();\n    let h = || p as fn() -> Pair<u8, u8> == c.output();\n}\n",
        ),
        "3|.status(), 8|.status(), 14|.status()|g, 21|.status(), 27|.status(), 35|.status(), 40|.spawn(), 43|.output(), 46|.status(), 51|.spawn(), 55|.spawn(), 60|.status(), 67|.status(), 73|.status(), 81|.output(), 87|.status(), 88|.output()",
    ),
    (
        concat!(
            "fn raw() {\n    let g = spawn_quiet();\n    c.r#spawn();\n    r#mod |= Flags { bits: 1 } | c.status().code();\n}\n",
            "fn paths() {\n    let g = spawn_quiet();\n    <std::thread::Builder>::spawn(builder, f);\n    <Command as Runs<A, B>>::status(&mut c);\n    Run::output(&mut c);\n    tokio::spawn(f);\n    std::thread::spawn(f);\n    c.status::<Code>();\n}\n",
            "fn values() {\n    let g = spawn_quiet();\n    let run = Command::status;\n    let split = libc::fork;\n    let start = libc::posix_spawn;\n}\n",
            "fn passed_path() {\n    let g = spawn_quiet();\n    retry(Command::status);\n}\n",
            "fn turbofish() {\n    let g = spawn_quiet();\n    Command::status::<>(&mut c);\n    tokio::spawn::<F>(f);\n    <Command as Ext>::output::<u8>(&mut c);\n}\n",
            "fn turbofish_alone() {\n    Command::spawn::<>(&mut c);\n}\n",
            "fn system_calls() {\n    let g = spawn_quiet();\n    unsafe { libc::syscall(220, 0) };\n    unsafe { libc::syscall(libc::SYS_clone, 0) };\n    unsafe { libc::syscall(libc::SYS_gettid) };\n    unsafe { libc::syscall(libc::SYS_clone_custom) };\n    unsafe { libc::syscall(SYS_getpid as i64) };\n    unsafe { libc::syscall(220, libc::SYS_gettid) };\n    syscall::run(SYS_gettid);\n}\n",
            "fn forks() {\n    let g = spawn_quiet();\n    unsafe { libc::vfork() };\n    unsafe { libc::clone(f, stack, 0, arg) };\n    unsafe { libc::daemon(0, 0) };\n    unsafe { libc::forkpty(a, b, c, d) };\n}\n",
            "fn others() {\n    let g = spawn_quiet();\n    unsafe { libc::wordexp(words, out, 0) };\n    unsafe { libc::system(line) };\n    unsafe { libc::posix_spawnp(a, b, c, d, e, f) };\n    unsafe { libc::close_range(3, 9, 0) };\n    reader.status();\n    crate::output::write(line);\n}\n",
            "fn listed_numbers() {\n    let g = spawn_quiet();\n    let numbers = [libc::SYS_fork, libc::SYS_vfork, libc::SYS_unshare, libc::SYS_close_range];\n}\n",
        ),
        "3|.spawn()|g, 4|.status()|g, 8|spawn|g, 9|status|g, 10|output|g, 11|spawn|g, 13|.status()|g, 17|status, 18|fork, 19|posix_spawn, 23|status, 27|status|g, 28|spawn|g, 29|output|g, 32|spawn, 36|syscall, 37|syscall, 37|SYS_clone, 40|syscall, 41|syscall, 42|syscall, 46|vfork, 47|libc::clone, 48|libc::daemon, 49|forkpty, 53|wordexp|g, 54|libc::system|g, 55|posix_spawnp|g, 56|close_range|g, 57|.status()|g, 62|SYS_fork, 62|SYS_vfork, 62|SYS_unshare, 62|SYS_close_range",
    ),
    (
        concat!(
            "fn imports() {\n    let g = spawn_quiet();\n    use libc as c;\n    use std::process::{Command as Run};\n    use libc::{self, system};\n    use tokio::spawn;\n    use std::thread::spawn;\n    use libc::system;\n    use libc::fork as split;\n    extern crate libc as sys;\n    type Run = Box<Command>;\n}\n",
            "unsafe extern \"C\" {\n    fn system(line: *const c_char) -> c_int;\n    fn wordexp(words: *const c_char, out: *mut Words, flags: c_int) -> c_int;\n}\n",
            "fn bare() {\n    let g = spawn_quiet();\n    unsafe { system(line) };\n}\n",
            "unsafe extern \"C\" {\n    safe fn system(line: *const c_char) -> c_int;\n    safe fn fork() -> c_int;\n}\n",
        ),
        "3|libc as, 4|Command as, 5|libc::{, 6|spawn, 8|libc::system, 9|fork, 10|libc as, 11|type Command, 14|system, 15|wordexp, 22|system, 23|fork",
    ),
    (
        concat!(
            "fn bound(m: Mode) {\n    let g = spawn_quiet();\n    let (Mode::A { .. } | Mode::B) = m else { return };\n    c.status();\n}\n",
            "fn arm(m: Mode) {\n    let g = spawn_quiet();\n    match m {\n        Mode::A { .. } | Mode::B => c.output(),\n    };\n    c.spawn();\n}\n",
            "fn event(event: Event) {\n    let g = spawn_quiet();\n    let (Event::Chunk { op, .. } | Event::Done { op, .. }) = event;\n    c.status();\n}\n",
        ),
        "4|.status()|g, 9|.output()|g, 11|.spawn()|g, 16|.status()|g",
    ),
    (
        concat!(
            "fn casts() {\n    let g = spawn_quiet();\n    let n = n as usize * 2 < len && c.status().is_ok();\n    let t = take::<{ (x as u8) < 2 }, B>(c.output());\n    let p = &raw const <Pair<A, B>>::CELL;\n    c.spawn();\n}\n",
            "fn bounds() -> impl Fn() + use<T> {\n    let g = spawn_quiet();\n    let f = p as for<'a> fn(&'a u8);\n    c.status();\n}\n",
            "fn block_then_operator(ready: bool) {\n    let g = spawn_quiet();\n    if ready { y }\n    let s = S { a: [0; 4] } | c.status();\n    let t: ty! { a < b } = v;\n    c.output();\n}\n",
        ),
        "3|.status()|g, 4|.output()|g, 6|.spawn()|g, 11|.status()|g, 16|.status()|g, 18|.output()|g",
    ),
    (
        concat!(
            "\u{feff}use libc::*; fn b() { let g = spawn_quiet(); c.status(); }\n",
            "fn a() {\n    let g = spawn_quiet();\n    unsafe { libc::fork() };\n}\n",
        ),
        "1|libc::*, 1|.status()|g, 4|fork",
    ),
    (
        concat!(
            "const STATUS: u8 = c.status();\n",
            "static RUN: fn() = || {\n    c.spawn();\n};\n",
            "struct S([u8; { c.output(); 4 }]);\n",
        ),
        "1|.status(), 3|.spawn(), 5|.output()",
    ),
];

pub const FUNCTIONS: (&str, &[(usize, &str)]) = (
    concat!(
        "fn free() {\n    c.status();\n    fn nested() {\n        c.output();\n    }\n    let f = || c.spawn();\n    let a = async { c.status() };\n}\n",
        "impl L {\n    fn method() {\n        c.status();\n    }\n}\n",
        "trait T {\n    fn provided() {\n        c.status();\n    }\n}\n",
        "const C: u8 = c.status();\n",
        "fn in_macro() {\n    m!(c.status());\n}\n",
    ),
    &[
        (2, "free"),
        (4, "nested"),
        (6, "free"),
        (7, "free"),
        (11, "method"),
        (16, "provided"),
        (19, ""),
        (21, "in_macro"),
    ],
);

pub const REFUSED: [(&str, &str); 3] = [
    (
        "fn case() {\n    let = 1;\n}\n",
        "2:9: expected one of: identifier, `::`",
    ),
    (
        "fn case() {\n    c.status();\n",
        "1:11: cannot parse string into token stream",
    ),
    (
        "fn case() {\n    c.status(); \u{1}\n}\n",
        "2:17: cannot parse string into token stream",
    ),
];
