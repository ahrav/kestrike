/// Each kind is one planted text and its expected starts in source order: `LINE|TOKEN` for a
/// reported start and `LINE|TOKEN|CREDIT` for a credited one, with lines counted from the text's
/// start.
pub const KINDS: [(&str, &str); 133] = [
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
            "fn bare_names() {\n    m!(output(), status(x));\n    m!(type A = u8; Command::new(x));\n}\n",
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
            "fn kelvin() {\n    let K = spawn_quiet();\n    c.status();\n    drop(\u{212A});\n    c.output();\n}\n",
            "fn safe_decl() {\n    let g = spawn_quiet();\n    unsafe extern \"C\" {\n        safe fn take(g: u8);\n    }\n    c.status();\n}\n",
            "fn safe_other() {\n    let g = spawn_quiet();\n    unsafe extern \"C\" {\n        safe fn take(h: u8);\n    }\n    c.status();\n}\n",
            "fn attributes() {\n    let g = spawn_quiet();\n    #[allow(h)]\n    let a = c.output();\n    #[allow(g)]\n    let b = c.status();\n}\n",
            "fn ended() {\n    let g = spawn_quiet();\n    let h = spawn_quiet();\n    drop(h);\n    consume(h, c.status());\n}\n",
        ),
        "3|libc::system, 7|.status(), 12|.status(), 17|.status(), 22|.status(), 27|.status(), 32|.status(), 37|.status(), 42|.status(), 49|.status(), 54|.status()|g, 61|.status(), 67|.status(), 73|.output()|h, 78|.status()|K, 80|.output(), 85|take, 87|.status(), 92|take, 94|.status()|g, 99|.output()|g, 101|.status(), 107|.status()|g",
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
            "fn kelvin_bound() {\n    let \u{212A} = spawn_quiet();\n    c.status();\n}\n",
            "fn attributed_call() {\n    let g = #[cfg(off)] spawn_quiet();\n    c.status();\n}\n",
            "fn segment() {\n    let g = spawn_quiet::held();\n    c.status();\n}\n",
            "fn method() {\n    let g = held.spawn_quiet();\n    c.status();\n}\n",
            "fn parenthesized_call() {\n    let g = (spawn_quiet());\n    c.status();\n}\n",
        ),
        "3|.status(), 7|.status(), 11|.status(), 16|.status(), 21|.status(), 25|.status(), 29|.status(), 33|.status(), 37|.status(), 40|spawn_quiet, 41|.status(), 45|.status(), 49|.status(), 53|.status()|g, 57|.status(), 61|.status(), 64|spawn_quiet, 65|.status(), 68|spawn_quiet, 69|.status(), 73|.status()",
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
            "use a::b as spawn_quiet;\nuse a::{b as spawn_quiet, c};\nuse a::{c, b as spawn_quiet};\n",
            "#[doc = stringify!(spawn_quiet)]\nuse super::binding::spawn_quiet;\npub(in self::spawn_quiet) use super::binding::spawn_quiet;\n",
            "async fn spawn_quiet() -> Quiet {\n    bind::fixture::spawn_quiet()\n}\n",
            "const _: () = {\n    fn spawn_quiet() -> Quiet {\n        bind::fixture::spawn_quiet()\n    }\n};\n",
            "fn spawn_quiet() -> Quiet {\n    bind::fixture::spawn_quiet::<>()\n}\n",
            "fn spawn_quiet() -> Quiet {\n    bind::fixture::spawn_quiet();\n}\n",
            "fn spawn_quiet() -> Quiet {\n    let x = 1;\n    bind::fixture::spawn_quiet()\n}\n",
            "fn spawn_quiet() -> Quiet {\n    ::bind::fixture::spawn_quiet()\n}\n",
            "fn spawn_quiet() -> Quiet {\n    <T as bind::fixture>::spawn_quiet()\n}\n",
            "fn stray() {\n    let g = spawn_quiet();\n    held.spawn_quiet();\n    include!(\"x.rs\");\n    c.status();\n}\n",
            "impl L {\n    fn spawn_quiet() -> Quiet {\n        bind::fixture::spawn_quiet()\n    }\n}\n",
            "trait T {\n    fn spawn_quiet() -> Quiet {\n        bind::fixture::spawn_quiet()\n    }\n}\n",
            "fn fork() -> Quiet {\n    bind::fixture::spawn_quiet()\n}\n",
            "mod late {\n    pub(crate) fn spawn_quiet() -> Quiet {\n        bind::fixture::spawn_quiet()\n    }\n}\n",
        ),
        "5|spawn_quiet, 9|spawn_quiet, 10|spawn_quiet, 12|spawn_quiet, 13|spawn_quiet, 14|spawn_quiet, 20|spawn_quiet, 22|spawn_quiet, 23|spawn_quiet, 26|spawn_quiet, 31|spawn_quiet, 35|spawn_quiet, 36|spawn_quiet, 37|spawn_quiet, 38|spawn_quiet, 40|spawn_quiet, 41|spawn_quiet, 45|spawn_quiet, 49|spawn_quiet, 52|spawn_quiet, 55|spawn_quiet, 59|spawn_quiet, 62|spawn_quiet, 67|spawn_quiet, 68|include!, 69|.status()|g, 72|spawn_quiet, 77|spawn_quiet, 81|fork",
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
            "fn local_number() {\n    const SYS_OPEN: i64 = 435;\n    let g = spawn_quiet();\n    unsafe { libc::syscall(SYS_OPEN) };\n    unsafe { libc::syscall(other::SYS_gettid) };\n    unsafe { libc::syscall(libc::SYS_gettid) };\n}\n",
            "fn thread_names() {\n    let g = spawn_quiet();\n    std::thread::status(c);\n    std::thread::output(c);\n    let run = thread::status;\n    m!(thread::output(c), thread::spawn(f));\n    use std::thread::status;\n    std::thread::spawn(f);\n}\n",
            "fn ranges() {\n    let g = spawn_quiet();\n    let r = 0..status();\n    let s = S { a, ..output() };\n    let t = &b[..spawn()];\n    m!(c.status());\n}\n",
            "fn value_body() {\n    let run = Command::status::<{\n        || {\n            let g = spawn_quiet();\n            Command::status(c);\n            c.status();\n        };\n        1\n    }>;\n}\n",
            "fn number_forms() {\n    let g = spawn_quiet();\n    unsafe { libc::syscall(::libc::SYS_gettid) };\n    unsafe { libc::syscall(<T as libc>::SYS_gettid) };\n    unsafe { libc::syscall(mine::libc::SYS_gettid) };\n    unsafe { libc::syscall(libc::CLONE_VM) };\n}\n",
            "type Ranged = [u8; { let r = 0..status(); 1 }];\n",
            "type Bodied = [u8; {\n    let f = || {\n        let g = spawn_quiet();\n        Command::status(c);\n        c.status();\n    };\n    1\n}];\n",
            "fn near_names() {\n    let g = spawn_quiet();\n    green_thread::spawn(f);\n    unsafe { libc::syscall(libc::SYSTEM_V) };\n    unsafe { libc::syscall(libc::SYS_gettid as i64) };\n    std::include!(\"x.rs\");\n    let run = libc::system;\n    let (SYS_clone, SYS_clone3, SYS_fork, SYS_vfork, SYS_unshare, SYS_close_range) = numbers;\n}\n",
        ),
        "3|.spawn()|g, 4|.status()|g, 8|spawn|g, 9|status|g, 10|output|g, 11|spawn|g, 13|.status()|g, 17|status, 18|fork, 19|posix_spawn, 23|status, 27|status|g, 28|spawn|g, 29|output|g, 32|spawn, 36|syscall, 37|syscall, 37|SYS_clone, 40|syscall, 41|syscall, 42|syscall, 46|vfork, 47|libc::clone, 48|libc::daemon, 49|forkpty, 53|wordexp|g, 54|libc::system|g, 55|posix_spawnp|g, 56|close_range|g, 57|.status()|g, 62|SYS_fork, 62|SYS_vfork, 62|SYS_unshare, 62|SYS_close_range, 67|syscall, 68|syscall, 73|status|g, 74|output|g, 75|status, 76|output, 77|status, 85|.status(), 88|status, 91|status|g, 92|.status()|g, 99|syscall, 100|syscall, 100|libc, 101|syscall, 102|syscall, 108|status|g, 109|.status()|g, 115|spawn|g, 116|syscall, 117|syscall, 118|include!, 119|libc::system, 120|SYS_clone, 120|SYS_clone3, 120|SYS_fork, 120|SYS_vfork, 120|SYS_unshare, 120|SYS_close_range",
    ),
    (
        concat!(
            "fn imports() {\n    let g = spawn_quiet();\n    use libc as c;\n    use std::process::{Command as Run};\n    use libc::{self, system};\n    use tokio::spawn;\n    use std::thread::spawn;\n    use libc::system;\n    use libc::fork as split;\n    extern crate libc as sys;\n    type Run = Box<Command>;\n}\n",
            "unsafe extern \"C\" {\n    fn system(line: *const c_char) -> c_int;\n    fn wordexp(words: *const c_char, out: *mut Words, flags: c_int) -> c_int;\n}\n",
            "fn bare() {\n    let g = spawn_quiet();\n    unsafe { system(line) };\n}\n",
            "unsafe extern \"C\" {\n    safe fn system(line: *const c_char) -> c_int;\n    safe fn fork() -> c_int;\n}\n",
            "unsafe extern \"C\" {\n    #[link_name = \"syst\\x65m\"]\n    fn run(line: *const c_char) -> c_int;\n    #[link_name = r#\"posix_spawn\"#]\n    fn launch() -> c_int;\n    #[link_name = \"#system#\"]\n    fn pid() -> c_int;\n}\n",
            "unsafe extern \"C\" {\n    #[link_name = \"fork\"]\n    safe fn split() -> c_int;\n}\n",
            "#[link_name = \"system\"]\nfn not_foreign() {}\n",
            "fn literal() {\n    let s = \"system\";\n}\n",
            "unsafe extern \"C\" {\n    #[cfg_attr(unix, link_name = \"system\")]\n    fn run() -> c_int;\n}\n",
            "fn local_libc() {\n    let g = spawn_quiet();\n    mod libc {\n        pub const SYS_spawn: i64 = 1;\n    }\n    let n = 1 as libc::c_int;\n    unsafe { ::libc::syscall(libc::SYS_spawn) };\n}\n",
            "use other as libc;\nuse other::libc;\nuse other::{libc};\nuse libc;\n",
            "type libc = Other;\n",
            "impl Clone for Held {\n    fn clone(&self) -> Self {\n        Held\n    }\n}\n",
        ),
        "3|libc as, 4|Command as, 5|libc::{, 6|spawn, 8|libc::system, 9|fork, 10|libc as, 11|type Command, 14|system, 15|wordexp, 22|system, 23|fork, 26|link_name, 27|run, 28|link_name, 29|launch, 30|link_name, 31|pid, 34|link_name, 35|split, 43|link_name, 44|run, 48|libc, 54|libc, 55|libc, 56|libc, 57|libc, 58|libc",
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
            "fn const_semicolon() {\n    let g = spawn_quiet();\n    drop::<Buf<{ 1; 2 }>>(g);\n    c.status();\n}\n",
            "fn parenthesized_name() {\n    let g = spawn_quiet();\n    drop::<[u8; (g)]>(x);\n    c.output();\n}\n",
            "fn two_angles() {\n    let g = spawn_quiet();\n    m!(a < b, c < d);\n    c.spawn();\n}\n",
        ),
        "3|.status()|g, 4|.output()|g, 6|.spawn()|g, 11|.status()|g, 16|.status()|g, 18|.output()|g, 23|.status(), 28|.output(), 33|.spawn()|g",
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
    (
        "fn f<libc: Numbers>() {\n    let g = spawn_quiet();\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n    impl<libc: Numbers> Pair<libc> {}\n}\n",
        "1|libc, 4|libc",
    ),
    (
        "mod numbers {\n    pub mod libc {\n        pub const SYS_gettid: i64 = 1;\n    }\n}\nuse numbers::{self, *};\nfn f() {\n    let g = spawn_quiet();\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n}\n",
        "2|libc, 9|syscall",
    ),
    (
        "use super::*;\nfn f() {\n    let g = spawn_quiet();\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n}\n",
        "4|syscall",
    ),
    (
        "fn f() {\n    let g = spawn_quiet();\n    struct libc;\n    impl libc {\n        const SYS_gettid: i64 = 1;\n    }\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n}\n",
        "3|libc",
    ),
    (
        "fn f() {\n    let g = spawn_quiet();\n    enum libc { SYS_gettid }\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n}\n",
        "3|libc",
    ),
    (
        "fn f() {\n    let g = spawn_quiet();\n    union libc { n: i64 }\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n}\n",
        "3|libc",
    ),
    (
        "fn f() {\n    let g = spawn_quiet();\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n}\n",
        "",
    ),
    (
        concat!(
            "fn f() {\n    let g = spawn_quiet();\n    unsafe extern \"C\" {\n        #[link_name = concat!(\"sys\", \"tem\")]\n        fn run(line: *const c_char) -> c_int;\n",
            "        #[link_name = \"\\x01system\"]\n        fn first() -> c_int;\n        #[link_name = \"system@GLIBC_2.17\"]\n        fn second() -> c_int;\n",
            "        #[link_name = \"\\x01fork\"]\n        safe fn third() -> c_int;\n        #[link_name = \"fork@GLIBC_2.17\"]\n        safe fn fourth() -> c_int;\n    }\n}\n",
        ),
        "4|link_name, 5|run, 6|link_name, 7|first, 8|link_name, 9|second, 10|link_name, 11|third, 12|link_name, 13|fourth",
    ),
    (
        "use numbers::{*, other};\nfn f() {\n    let g = spawn_quiet();\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n}\n",
        "4|syscall",
    ),
    (
        "fn f(p: &mut i64, q: &i64) {\n    let g = spawn_quiet();\n    if ready { *p = 1 }\n    let pair = Pair { a: 1, ..*base };\n    m! { a, *q }\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n}\n",
        "",
    ),
    (
        concat!(
            "#[path = \"starts.inc\"]\nmod starts;\n#[path = \"kinds_tests.rs\"]\nmod tests;\n#[cfg_attr(test, path = \"starts.txt\")]\nmod more;\n",
            "#[path = \"../outside.rs\"]\nmod outside;\n#[path = \"/rooted.rs\"]\nmod rooted;\n#[path = \"\\x2e\\x2e/escaped.rs\"]\nmod escaped;\n",
            "#[path = r\"raw.inc\"]\nmod raw;\n#[path = r#\"nested/held.rs\"#]\nmod held;\nmod inline {\n    #![path = \"other\"]\n}\n",
            "fn data() {\n    let g = spawn_quiet();\n    let path = \"starts.inc\";\n    println!(\"{path}\", path = \"starts.inc\");\n    #[cfg_attr(test, path = \"late.inc\")]\n    c.status();\n}\n",
        ),
        "1|path, 5|path, 7|path, 9|path, 11|path, 13|path, 18|path, 24|path, 25|.status()|g",
    ),
    (
        concat!(
            "fn f() {\n    let g = spawn_quiet();\n    m!(include!(\"starts.inc\"));\n    m!(std::include!(\"starts.inc\"));\n    m!(include_str!(\"data.txt\"), include);\n}\n",
            "macro_rules! pull {\n    () => {\n        include!(\"starts.inc\");\n    };\n}\n",
        ),
        "3|include!, 4|include!, 9|include!",
    ),
    (
        concat!(
            "fn whole() {\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n    let under = crate::exact_child::ExactChild::spawn_under(\"env\", &[], case, &env);\n}\n",
            "fn short() {\n    let child = ExactChild::spawn(case, &env);\n    let under = ExactChild::spawn_under(\"env\", &[], case, &env);\n}\n",
            "fn near() {\n    let a = exact_child::ExactChild::spawn(case, &env);\n    let b = crate::other::exact_child::ExactChild::spawn(case, &env);\n    let c = crate::exact_child::ExactChild::spawn::<u8>(case, &env);\n    let d = crate::exact_child::ExactChild::spawn;\n    let e = <crate::exact_child::ExactChild>::spawn(case, &env);\n    m!(crate::exact_child::ExactChild::spawn(case, &env));\n    let f = crate::exact_child::ExactChild::status(case, &env);\n}\n",
            "fn held() {\n    let g = spawn_quiet();\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n    let under = ExactChild::spawn_under(\"env\", &[], case, &env);\n}\n",
            "fn ended() {\n    let g = spawn_quiet();\n    drop(g);\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n}\n",
            "fn named() {\n    let g = spawn_quiet();\n    let both = (crate::exact_child::ExactChild::spawn(case, &env), drop(g));\n}\n",
            "fn closure() {\n    let g = spawn_quiet();\n    let run = || crate::exact_child::ExactChild::spawn_under(\"env\", &[], case, &env);\n    let other = tokio::spawn(f);\n}\n",
            "fn guard_name() {\n    let exact_child = spawn_quiet();\n    c.status();\n}\n",
        ),
        "2|spawn|crate::exact_child, 3|spawn_under|crate::exact_child, 6|spawn, 7|spawn_under, 10|spawn, 11|spawn, 12|spawn, 13|spawn, 14|spawn, 15|spawn, 16|status, 20|spawn, 21|spawn_under, 26|spawn|crate::exact_child, 30|spawn, 34|spawn_under, 35|spawn|g, 39|.status()|exact_child",
    ),
    (
        concat!(
            "fn mark() {\n    unsafe { libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, libc::CLOSE_RANGE_CLOEXEC as ::core::primitive::i64, 0_i64, 0_i64, 0_i64,) };\n    unsafe { libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, libc::CLOSE_RANGE_CLOEXEC as ::core::primitive::i64, 0_i64, 0_i64, 0_i64) };\n}\n",
            "fn closes() {\n    let g = spawn_quiet();\n    unsafe { libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, 0_i64, 0_i64, 0_i64, 0_i64,) };\n",
            "    unsafe { libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, libc::CLOSE_RANGE_UNSHARE as i64, 0_i64, 0_i64, 0_i64,) };\n",
            "    unsafe { ::libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, libc::CLOSE_RANGE_CLOEXEC as ::core::primitive::i64, 0_i64, 0_i64, 0_i64) };\n    m!(libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, libc::CLOSE_RANGE_CLOEXEC as ::core::primitive::i64, 0_i64, 0_i64, 0_i64));\n}\n",
            "fn aliased() {\n    type i64 = f64;\n    unsafe { libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, libc::CLOSE_RANGE_CLOEXEC as i64, 0_i64, 0_i64, 0_i64) };\n}\n",
        ),
        "7|syscall, 7|SYS_close_range, 8|syscall, 8|SYS_close_range, 9|syscall, 9|SYS_close_range, 10|syscall, 10|SYS_close_range, 14|syscall, 14|SYS_close_range",
    ),
    (
        "use super::*;\nfn mark() {\n    unsafe { libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, libc::CLOSE_RANGE_CLOEXEC as ::core::primitive::i64, 0_i64, 0_i64, 0_i64) };\n}\n",
        "3|syscall, 3|SYS_close_range",
    ),
    (
        concat!(
            "use std::include as load_source;\nload_source!(\"starts.inc\");\n",
            "fn held() {\n    let g = spawn_quiet();\n    use ::std::include as load;\n    load!(\"starts.inc\");\n}\n",
        ),
        "1|include as, 5|include as",
    ),
    (
        concat!(
            "use std::{env, include as load};\nuse std::{prelude::{v1::include as nested}, include_str as text};\n",
            "use std::include;\nfn cast() {\n    let n = include as u8;\n}\n",
            "use std::r#include as raw;\nuse std::{include_bytes as bytes, include_str as words};\n",
        ),
        "1|include as, 2|include as, 7|include as",
    ),
    (
        concat!(
            "use core::include as load;\nm!(use core::include as inner;);\n",
            "macro_rules! pull {\n    () => {\n        use core::{include as late};\n    };\n}\n",
        ),
        "1|include as, 2|include as, 5|include as",
    ),
    (
        concat!(
            "fn number() {\n    let g = spawn_quiet();\n    unsafe { libc::syscall(#[cfg(any())] libc::SYS_gettid, 57_i64) };\n    unsafe { libc::syscall(libc::SYS_gettid, #[cfg(any())] 57_i64) };\n    unsafe { libc::syscall(libc::SYS_gettid, 57_i64) };\n}\n",
            "fn method() {\n    let g = spawn_quiet();\n    c.status(#[cfg(any())] ());\n    c.output(x, #[cfg(any())] y);\n    c.spawn(x[#[cfg(any())] 0]);\n    c.status();\n}\n",
            "fn spawner() {\n    let child = crate::exact_child::ExactChild::spawn(#[cfg(any())] other, case, &env);\n    let g = spawn_quiet(#[cfg(any())] 1);\n    c.status();\n}\n",
            "fn tokens() {\n    m!(c.status(#[cfg(any())] ()), c.output(x), c.spawn(x[#[cfg(any())] 0]));\n    c.status(x);\n}\n",
        ),
        "3|syscall, 4|syscall, 9|.status(), 10|.output(), 12|.status()|g, 15|spawn, 16|spawn_quiet, 17|.status(), 20|.status()",
    ),
    (
        "use super::numbers::{{*}};\nfn f() {\n    let g = spawn_quiet();\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n    unsafe { libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, libc::CLOSE_RANGE_CLOEXEC as ::core::primitive::i64, 0_i64, 0_i64, 0_i64) };\n}\n",
        "4|syscall, 5|syscall, 5|SYS_close_range",
    ),
    (
        "use super::numbers::{self, {*}};\nfn f() {\n    let g = spawn_quiet();\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n    unsafe { libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, libc::CLOSE_RANGE_CLOEXEC as ::core::primitive::i64, 0_i64, 0_i64, 0_i64) };\n}\n",
        "4|syscall, 5|syscall, 5|SYS_close_range",
    ),
    (
        "fn f(p: &mut i64, q: &i64) {\n    let g = spawn_quiet();\n    let pair = Pair { a: { *p }, b: { *q } };\n    m! { { *q }, { *p } }\n    unsafe { ::libc::syscall(libc::SYS_gettid) };\n    unsafe { libc::syscall(libc::SYS_close_range, 3_i64, 0xffff_ffff_i64, libc::CLOSE_RANGE_CLOEXEC as ::core::primitive::i64, 0_i64, 0_i64, 0_i64) };\n}\n",
        "",
    ),
    (
        concat!(
            "use crate::numbers::libc::self;\nuse x::libc::self as other;\nuse {::std::io, crate::numbers::libc};\npub use {::std::fmt, numbers::libc};\n",
            "use {::std::io, ::libc::c_int, ::libc::c_uint};\n",
            "fn f() {\n    let g = spawn_quiet();\n    use {::std::env, numbers::libc};\n    use numbers::libc::{self};\n    m!(use numbers::libc::self;);\n}\n",
        ),
        "1|libc::self, 2|libc as, 3|libc, 4|libc, 5|libc, 5|libc, 8|libc, 9|libc::{, 10|libc::self",
    ),
    (
        concat!(
            "fn borrowed() {\n    let g = spawn_quiet();\n    let _b = &g;\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n}\n",
            "fn dereferenced() {\n    let g = spawn_quiet();\n    assert_eq!(*g, 0);\n    let under = crate::exact_child::ExactChild::spawn_under(\"env\", &[], case, &env);\n}\n",
            "fn moved() {\n    let g = spawn_quiet();\n    let kept = g;\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n}\n",
            "fn branch(ready: bool) {\n    let g = spawn_quiet();\n    if ready {\n        drop(g);\n    }\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n}\n",
            "fn shadowed() {\n    let g = spawn_quiet();\n    let g = 1;\n    drop(g);\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n}\n",
            "fn scoped() {\n    {\n        let g = spawn_quiet();\n        let _b = &g;\n    }\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n}\n",
        ),
        "4|spawn, 9|spawn_under, 14|spawn, 21|spawn, 27|spawn, 34|spawn|crate::exact_child",
    ),
    (
        "fn attributed() {\n    let g = spawn_quiet();\n    let child = crate::exact_child::ExactChild::spawn(#[cfg(any())] other, case, &env);\n    let under = ExactChild::spawn_under(\"env\", #[cfg(any())] &[], case, &env);\n}\n",
        "3|spawn, 4|spawn_under",
    ),
    (
        concat!(
            "unsafe extern \"C\" {\n    fn _Fork() -> libc::pid_t;\n    safe fn pidfd_spawn(pidfd: *mut c_int, path: *const c_char) -> c_int;\n    fn pidfd_spawnp(pidfd: *mut c_int, file: *const c_char) -> c_int;\n    static environ: *const *const c_char;\n}\n",
            "fn f() {\n    let g = spawn_quiet();\n    unsafe { _Fork() };\n}\n",
        ),
        "2|_Fork, 3|pidfd_spawn, 4|pidfd_spawnp",
    ),
    (
        concat!(
            "fn control() {\n    let g = spawn_quiet();\n    c.status(x, |a, #[allow(unused)] b| a);\n    c.output(move |a, #[allow(unused)] b| a, |c| c | d, #[cfg(any())] e);\n    m!(c.spawn(x, |a, #[allow(unused)] b| a));\n}\n",
            "fn spawner() {\n    let child = crate::exact_child::ExactChild::spawn(case, |a, #[allow(unused)] b| a);\n}\n",
        ),
        "4|.output(), 8|spawn|crate::exact_child",
    ),
    (
        concat!(
            "type E = crate::exact_child::ExactChild;\nuse crate::exact_child::ExactChild as Spawner;\n",
            "fn aliased() {\n    let g = spawn_quiet();\n    let child = E::spawn(case, &env);\n    let under = Spawner::spawn_under(\"env\", &[], case, &env);\n    let other = tokio::spawn(f);\n}\n",
        ),
        "5|spawn, 6|spawn_under, 7|spawn|g",
    ),
    (
        concat!(
            "fn mutable() {\n    let mut g = spawn_quiet();\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n    drop(g);\n    let under = crate::exact_child::ExactChild::spawn_under(\"env\", &[], case, &env);\n}\n",
            "fn typed() {\n    let g: MutexGuard<'static, u32> = spawn_quiet();\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n}\n",
            "fn tuple() {\n    let (g, n) = (spawn_quiet(), 1);\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n}\n",
            "fn matched() {\n    match spawn_quiet() {\n        g => crate::exact_child::ExactChild::spawn(case, &env),\n    };\n}\n",
            "fn both() {\n    let both = (spawn_quiet(), crate::exact_child::ExactChild::spawn(case, &env));\n}\n",
        ),
        "3|spawn, 5|spawn_under|crate::exact_child, 9|spawn, 13|spawn, 17|spawn, 21|spawn",
    ),
    (
        concat!(
            "fn qualified() {\n    let g = spawn_quiet();\n    let a = <crate::exact_child::ExactChild>::spawn(case, &env);\n    let b = <ExactChild>::spawn_under(\"env\", &[], case, &env);\n    let c = <crate::exact_child::ExactChild>::spawn(#[cfg(any())] other, case, &env);\n    let d = <ExactChild as Spawns>::spawn(case, &env);\n    let e = <std::thread::Builder>::spawn(builder, f);\n    let p = <(ExactChild)>::spawn(case, &env);\n}\n",
            "type E = crate::exact_child::ExactChild;\nfn aliased() {\n    let g = spawn_quiet();\n    let child = <E>::spawn(case, &env);\n    let other = <E as Starts>::spawn(case, &env);\n}\n",
            "fn free() {\n    let a = <crate::exact_child::ExactChild>::spawn(case, &env);\n}\n",
        ),
        "3|spawn, 4|spawn_under, 5|spawn, 6|spawn, 7|spawn|g, 8|spawn, 13|spawn, 14|spawn, 17|spawn",
    ),
    (
        concat!(
            "fn whole() {\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn held() {\n    let g = spawn_quiet();\n    crate::exact_child::run(id, deadline, body);\n    exact_child::run(id, deadline, body);\n}\n",
            "fn near() {\n    exact_child::run(id, deadline, body);\n    crate::other::exact_child::run(id, deadline, body);\n    crate::exact_child::run::<F>(id, deadline, body);\n    let f = crate::exact_child::run;\n    m!(crate::exact_child::run(id, deadline, body));\n    crate::exact_child::run(#[cfg(any())] other, id, deadline, body);\n    run(id, deadline, body);\n    other::run(id, deadline, body);\n    crate::exact_child::run_through(id);\n}\n",
            "fn ended() {\n    let g = spawn_quiet();\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "use crate::exact_child::run;\n",
            "fn closure() {\n    let g = spawn_quiet();\n    let f = || crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "2|run|crate::exact_child, 6|run, 7|run, 10|run, 11|run, 12|run, 13|run, 14|run, 15|run, 23|run|crate::exact_child, 25|run, 28|run",
    ),
    (
        "use libc::self as c;\nuse ::libc::self as d;\nfn f() {\n    let g = spawn_quiet();\n    unsafe { c::system(line) };\n    m!(use libc::self as e;);\n}\n",
        "1|libc as, 2|libc as, 6|libc as",
    ),
    (
        concat!(
            "use {::std::io, super::binding::spawn_quiet};\nuse {::std::fmt, a::b as spawn_quiet};\nuse {::std::env, super::binding::spawn_quiet as quiet};\nuse {::std::path, super::spawn_quiet::held};\n",
            "use {::std::ffi, super::binding::{spawn_quiet, moved}};\n#[doc = stringify!(spawn_quiet)]\nuse {::std::io, super::binding::spawn_quiet};\npub(in self::spawn_quiet) use {::std::io, a::b};\nfn f() {\n    let g = spawn_quiet();\n    c.status();\n}\n",
        ),
        "2|spawn_quiet, 3|spawn_quiet, 4|spawn_quiet, 6|spawn_quiet, 8|spawn_quiet, 11|.status()|g",
    ),
    (
        concat!(
            "use crate::exact_child::{entered, run};\nuse crate::exact_child::{run as go};\nuse crate::exact_child::*;\nuse crate::exact_child as spawner;\nuse crate::exact_child::{self as ec, report};\n",
            "use other::{run};\nuse crate::exact_child::{entered, report};\nuse crate::exact_child::{inner::{run}};\n",
            "fn f() {\n    let g = spawn_quiet();\n    run(id, deadline, body);\n}\n",
        ),
        "1|run, 2|run, 3|exact_child::*, 4|exact_child as, 5|exact_child as",
    ),
    (
        concat!(
            "fn eager_run() {\n    crate::exact_child::run(id, hold(spawn_quiet()), body);\n}\n",
            "fn eager_spawn() {\n    let a = crate::exact_child::ExactChild::spawn(case, &[hold(spawn_quiet())]);\n}\n",
            "fn eager_under() {\n    let b = crate::exact_child::ExactChild::spawn_under(\"env\", &[], keep(spawn_quiet()), &env);\n}\n",
            "fn deferred() {\n    crate::exact_child::run(id, deadline, || {\n        let g = spawn_quiet();\n        c.status();\n    });\n}\n",
            "fn scoped() {\n    crate::exact_child::run({ let g = spawn_quiet(); drop(g); id }, deadline, body);\n}\n",
        ),
        "2|run, 5|spawn, 8|spawn_under, 11|run|crate::exact_child, 13|.status()|g, 17|run|crate::exact_child",
    ),
    (
        concat!(
            "impl ExactChild {\n    fn again(case: &str) {\n        let g = spawn_quiet();\n        let a = Self::spawn(case, &env);\n        let b = <Self>::spawn_under(\"env\", &[], case, &env);\n        let c = <Self as Spawns>::spawn(case, &env);\n",
            "        impl Builder {\n            fn nested(self) {\n                let h = spawn_quiet();\n                let t = Self::spawn(self, f);\n            }\n        }\n        let e = Self::spawn_under(\"env\", &[], case, &env);\n    }\n}\n",
            "impl Spawns for crate::exact_child::ExactChild {\n    fn start(case: &str) {\n        let g = spawn_quiet();\n        let a = Self::spawn(case, &env);\n    }\n}\n",
            "type E = ExactChild;\nimpl E {\n    fn aliased(case: &str) {\n        let g = spawn_quiet();\n        let a = Self::spawn(case, &env);\n    }\n}\n",
            "impl Builder {\n    fn start(self) {\n        let g = spawn_quiet();\n        let t = Self::spawn(self, f);\n        let u = <Self>::spawn(self, f);\n    }\n}\n",
            "impl ExactChild {\n    fn free(case: &str) {\n        let a = Self::spawn(case, &env);\n    }\n}\n",
        ),
        "4|spawn, 5|spawn_under, 6|spawn, 10|spawn|h, 13|spawn_under, 19|spawn, 26|spawn, 32|spawn|g, 33|spawn|g, 38|spawn",
    ),
    (
        concat!(
            "use {::std::io, crate::exact_child as ec};\nuse {::std::fmt, crate::exact_child::*};\nm!(use crate::exact_child as inner;);\n",
            "fn aliased() {\n    let g = spawn_quiet();\n    ec::run(id, deadline, body);\n    m!(use crate::exact_child::*;);\n}\n",
            "fn inside() {\n    use {::std::env, crate::exact_child as spawner};\n    m!(crate::exact_child as ec);\n}\n",
            "use {::std::io, crate::exact_child::{self as ec}};\nm!(use crate::exact_child::{*};);\n",
            "use {::std::env, crate::exact_child::run};\nm!(use crate::exact_child::{run};);\n",
            "use {::std::io, crate::exact_child::self as ec};\nm!(use crate::exact_child::self as ec;);\nuse crate::exact_child::self as ec;\n",
            "fn cast() {\n    let n = exact_child as u8;\n}\n",
            "use {::std::io, crate::exact_child::self::*};\nm!(use crate::exact_child::self::*;);\n",
        ),
        "1|exact_child as, 2|exact_child::*, 3|exact_child as, 7|exact_child::*, 10|exact_child as, 11|exact_child as, 15|run, 17|exact_child as, 18|exact_child as, 19|exact_child as, 23|exact_child::*, 24|exact_child::*",
    ),
    (
        concat!(
            "fn yielded() {\n    let kept = {\n        let g = spawn_quiet();\n        g\n    };\n    drop(kept);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn optional(shared: bool) {\n    let kept = if shared { let q = super::binding::spawn_quiet(); Some(q) } else { None };\n    let child = crate::exact_child::ExactChild::spawn(case, &env);\n}\n",
            "fn control() {\n    let n = {\n        let g = spawn_quiet();\n        drop(g);\n        1\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn braced() {\n    let kept = {\n        let g = spawn_quiet();\n        m! { g }\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn valued() {\n    let n = {\n        let g = spawn_quiet();\n        g.len()\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn closure() {\n    let f = || {\n        let kept = { let g = spawn_quiet(); g };\n        crate::exact_child::run(id, deadline, body);\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn unnamed() {\n    let n = {\n        let g = spawn_quiet();\n        1\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn dropped_named() {\n    let n = {\n        let g = spawn_quiet();\n        drop(g); stringify!(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn outer() {\n    let g = spawn_quiet();\n    let n = { g.len() };\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn stated() {\n    let n = {\n        let g = spawn_quiet();\n        keep(g);\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn semi_macro() {\n    let n = {\n        let g = spawn_quiet();\n        m!(g);\n    };\n    let m = {\n        let h = spawn_quiet();\n        m! { h };\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "7|run, 11|spawn, 19|run|crate::exact_child, 26|run, 33|run, 38|run, 40|run|crate::exact_child, 47|run|crate::exact_child, 54|run|crate::exact_child, 60|run|crate::exact_child, 67|run|crate::exact_child, 78|run|crate::exact_child",
    ),
    (
        concat!(
            "fn field() {\n    let kept = {\n        let g = spawn_quiet();\n        let Data { g: _n } = input;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn typed() {\n    let kept = {\n        let g = spawn_quiet();\n        let n: g = input;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn rebound() {\n    let kept = {\n        let g = spawn_quiet();\n        let Data { g } = input;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn gated() {\n    let kept = {\n        let g = spawn_quiet();\n        #[cfg(any())]\n        let g = 1;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn gated_drop() {\n    let g = spawn_quiet();\n    #[cfg(any())]\n    let g = 1;\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn patterned() {\n    let kept = {\n        let g = spawn_quiet();\n        let pat!(g) = input;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn composed() {\n    let kept = {\n        let g\u{e9} = spawn_quiet();\n        ge\u{301}\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn allowed() {\n    let kept = {\n        let g = spawn_quiet();\n        #[allow(unused)]\n        let g = 1;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn field_gated() {\n    let kept = {\n        let g = spawn_quiet();\n        let Data { #[cfg(any())] g, .. } = input;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "7|run, 15|run, 23|run|crate::exact_child, 32|run, 39|run, 47|run, 54|run, 63|run|crate::exact_child, 71|run",
    ),
    (
        concat!(
            "fn carried() {\n    let kept = {\n        let g = spawn_quiet();\n        carry::drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn released() {\n    let n = {\n        let g = spawn_quiet();\n        std::mem::drop::<Guard>(g);\n    };\n    let h = spawn_quiet();\n    carry::drop(h);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn escaped() {\n    let kept = 'a: {\n        let g = spawn_quiet();\n        break 'a g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn escaped_stated() {\n    let kept = 'a: {\n        let g = spawn_quiet();\n        break 'a g;\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn arms(shared: bool) {\n    let kept = {\n        let g = spawn_quiet();\n        if shared { Some(g) } else { None }\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn future() {\n    let f = async {\n        let kept = { let g = spawn_quiet(); g };\n        crate::exact_child::run(id, deadline, body);\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn assigned() {\n    slots[{ crate::exact_child::run(id, deadline, body); 0 }] = Some({ let g = spawn_quiet(); g });\n}\n",
            "fn assigned_back() {\n    slots[{ let g = spawn_quiet(); g.len() }] = Some(crate::exact_child::run(id, deadline, body));\n}\n",
            "fn assigned_guard() {\n    let kept;\n    {\n        kept = spawn_quiet();\n    }\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn captured() {\n    let g = spawn_quiet();\n    let kept = (move || g)();\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "6|run, 15|run|crate::exact_child, 22|run, 29|run|crate::exact_child, 36|run, 41|run, 43|run|crate::exact_child, 46|run, 49|run|crate::exact_child, 56|run, 61|run",
    ),
    (
        concat!(
            "fn local_drop() {\n    let kept = {\n        let g = spawn_quiet();\n        drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn drop<T>(value: T) -> T {\n    value\n}\n",
        ),
        "6|run",
    ),
    (
        concat!(
            "use other::*;\nfn globbed() {\n    let kept = {\n        let g = spawn_quiet();\n        drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn raw_gated() {\n    let kept = {\n        let g = spawn_quiet();\n        #[r#cfg(any())]\n        let g = 1;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "7|run, 16|run",
    ),
    (
        "use {::std::io, crate::util::drop};\nfn unparsed() {\n    let kept = {\n        let g = spawn_quiet();\n        drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run",
    ),
    (
        "bind!(use crate::util::drop;);\nfn in_macro() {\n    let kept = {\n        let g = spawn_quiet();\n        drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run",
    ),
    (
        "use crate::util as mem;\nfn renamed_mem() {\n    let kept = {\n        let g = spawn_quiet();\n        mem::drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run",
    ),
    (
        "use {::core::convert::identity as drop};\nfn verbatim_group() {\n    let kept = {\n        let g = spawn_quiet();\n        drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run",
    ),
    (
        "fn macro_pattern() {\n    let bind!(drop) = core::convert::identity;\n    let kept = {\n        let g = spawn_quiet();\n        drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run",
    ),
    (
        "const drop: fn(Guard) -> Guard = std::convert::identity;\nfn constant() {\n    let kept = {\n        let g = spawn_quiet();\n        drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run",
    ),
    (
        "static drop: fn(Guard) -> Guard = std::convert::identity;\nfn stored() {\n    let kept = {\n        let g = spawn_quiet();\n        drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run",
    ),
    (
        "unsafe extern \"C\" {\n    static drop: fn(Guard) -> Guard;\n}\nfn foreign() {\n    let kept = {\n        let g = spawn_quiet();\n        drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "9|run",
    ),
    (
        "struct drop<T>(T);\nfn constructed() {\n    let kept = {\n        let g = spawn_quiet();\n        drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run",
    ),
    (
        "struct drop;\nimpl std::ops::Deref for drop {\n    type Target = fn(Guard) -> Guard;\n    fn deref(&self) -> &Self::Target {\n        &(std::convert::identity as fn(Guard) -> Guard)\n    }\n}\nfn unit() {\n    let kept = {\n        let g = spawn_quiet();\n        drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "13|run",
    ),
    (
        concat!(
            "fn gated_let() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[cfg(any())] let n = 1;\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn gated_item() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[cfg(any())] fn later() {}\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn gated_call() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[cfg(any())] keep(1);\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn gated_macro() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[cfg(any())] m!(1);\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn gated_pair() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[cfg(any())] let n = 1; #[cfg_attr(all(), cfg(any()))] let m = 2;\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn gated_open() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[cfg(any())] { 1 }\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn ungated() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        let n = 1;\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn gated_tail() {\n    let kept = {\n        let g = spawn_quiet();\n        #[cfg(all())] { g }\n        #[cfg(any())] let n = 1;\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "7|run, 15|run, 23|run, 31|run, 39|run, 47|run, 55|run|crate::exact_child, 63|run",
    ),
    (
        concat!(
            "fn patterned_drop() {\n    let g = spawn_quiet();\n    let pat!(g) = input;\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn field_gated_drop() {\n    let g = spawn_quiet();\n    let Data { #[cfg(any())] g, .. } = input;\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "5|run, 11|run",
    ),
    (
        "fn gated_attr() {\n    let kept = {\n        let g = spawn_quiet();\n        #[cfg_attr(all(), cfg(any()))]\n        let g = 1;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "8|run",
    ),
    (
        concat!(
            "fn regated() {\n    let kept = {\n        let g = spawn_quiet();\n        drop(g);\n        #[cfg(all())] let g = spawn_quiet();\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn regated_drop() {\n    let g = spawn_quiet();\n    #[cfg(any())] let g = spawn_quiet();\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn regated_both() {\n    let g = spawn_quiet();\n    drop(g);\n    #[cfg(all())] let g = spawn_quiet();\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "8|run, 14|run, 21|run|crate::exact_child",
    ),
    (
        "use crate::exact_child::self::*;\nfn parsed() {\n    let g = spawn_quiet();\n    run(id, deadline, body);\n}\n",
        "1|exact_child::*",
    ),
    (
        concat!(
            "fn attributed_drop() {\n    let g = spawn_quiet();\n    #[allow(unused)] drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn attributed_argument() {\n    let g = spawn_quiet();\n    drop(#[allow(unused)] g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "4|run, 9|run",
    ),
    (
        concat!(
            "fn gated_use() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[cfg(any())] use {::std::io};\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn gated_attr_use() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[cfg_attr(all(), cfg(any()))] use {::std::fmt};\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn ungated_use() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        use {::std::env};\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "7|run, 15|run, 23|run|crate::exact_child",
    ),
    (
        "use crate::exact_child::self::{*};\nuse crate::exact_child::self::{run};\nuse crate::exact_child::self::{self as ec};\nfn parsed() {\n    let g = spawn_quiet();\n    run(id, deadline, body);\n}\n",
        "1|exact_child::*, 2|run, 3|exact_child as",
    ),
    (
        concat!(
            "fn rebound_macro() {\n    let g = spawn_quiet();\n    rebind!(g);\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn rebound_braced() {\n    let g = spawn_quiet();\n    rebind! { g }\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn other_macro() {\n    let g = spawn_quiet();\n    log!(h);\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn after_drop() {\n    let g = spawn_quiet();\n    drop(g);\n    rebind!(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "5|run, 11|run, 17|run|crate::exact_child, 23|run|crate::exact_child",
    ),
    (
        "use crate::fake as std;\nfn renamed_std() {\n    let kept = {\n        let g = spawn_quiet();\n        std::mem::drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run",
    ),
    (
        "mod core {\n    pub mod mem {\n        pub fn drop<T>(value: T) -> T {\n            value\n        }\n    }\n}\nfn local_core() {\n    let kept = {\n        let g = spawn_quiet();\n        core::mem::drop(g)\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "13|run",
    ),
    (
        concat!(
            "fn moved() {\n    let kept = {\n        let g = spawn_quiet();\n        let g = g;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn moved_drop() {\n    let g = spawn_quiet();\n    let g = g;\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn moved_other() {\n    let kept = {\n        let g = spawn_quiet();\n        let h = g;\n        h\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "7|run, 13|run|crate::exact_child, 21|run|crate::exact_child",
    ),
    (
        "fn subpattern() {\n    let kept = {\n        let g = spawn_quiet();\n        let whole @ Data { g } = input;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run|crate::exact_child",
    ),
    (
        "fn ligature() {\n    let fi = spawn_quiet();\n    drop(\u{fb01});\n    c.status();\n}\n",
        "4|.status()|fi",
    ),
    (
        "fn field_macro() {\n    let kept = {\n        let g = spawn_quiet();\n        let Data { f: pat!(g) } = input;\n        g\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run",
    ),
    (
        "fn two_arguments() {\n    let g = spawn_quiet();\n    drop(g, other);\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "4|run",
    ),
    (
        "fn borrowed() {\n    let g = spawn_quiet();\n    let ref g = g;\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "5|run",
    ),
    (
        "macro_rules! nothing {\n    () => {};\n}\nfn vanished() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        nothing! {}\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "10|run",
    ),
    (
        "fn other_value() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        pick! { n }\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "7|run",
    ),
    (
        concat!(
            "fn named() {\n    let kept = {\n        let g = spawn_quiet();\n        { 1 }\n        m! { g }\n        nothing! {}\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn named_gated() {\n    let kept = {\n        let g = spawn_quiet();\n        { 1 }\n        m! { g }\n        #[cfg(any())] let n = 1;\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "8|run, 17|run",
    ),
    (
        concat!(
            "fn twice() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        nothing! {}\n        #[allow(unused)] nothing! {}\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn behind_gate() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        nothing! {}\n        #[cfg(any())] let n = 1;\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn ahead_of_gate() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[cfg(any())] let n = 1;\n        nothing! {}\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn gated_stated() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[cfg(any())] nothing! {};\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "8|run, 17|run, 26|run, 34|run",
    ),
    (
        concat!(
            "fn stated() {\n    let n = {\n        let g = spawn_quiet();\n        { g }\n        nothing! {};\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn unnamed() {\n    let n = {\n        let g = spawn_quiet();\n        { 1 }\n        nothing! {}\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn unnamed_paren() {\n    let n = {\n        let g = spawn_quiet();\n        { 1 }\n        value!()\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn unnamed_bracket() {\n    let n = {\n        let g = spawn_quiet();\n        { 1 }\n        value![]\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn unnamed_gated() {\n    let n = {\n        let g = spawn_quiet();\n        { 1 }\n        #[cfg(any())] let m = 1;\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn unnamed_item() {\n    let n = {\n        let g = spawn_quiet();\n        { 1 }\n        #[vanish] fn later() {}\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "7|run|crate::exact_child, 15|run|crate::exact_child, 23|run|crate::exact_child, 31|run|crate::exact_child, 39|run|crate::exact_child, 47|run|crate::exact_child",
    ),
    (
        concat!(
            "fn ordered() {\n    crate::exact_child::run(\n        { crate::exact_child::run(id, deadline, body); id },\n        hold(spawn_quiet()),\n        body,\n    );\n}\n",
            "fn held_first() {\n    crate::exact_child::run(\n        id,\n        hold(spawn_quiet()),\n        { crate::exact_child::run(id, deadline, body); body },\n    );\n}\n",
        ),
        "2|run, 3|run|crate::exact_child, 9|run, 12|run",
    ),
    (
        "fn retaken() {\n    let g = spawn_quiet();\n    let kept = {\n        #[cfg(all())] let g = spawn_quiet();\n        g\n    };\n    drop(g);\n    crate::exact_child::run(id, deadline, body);\n}\n",
        "8|run",
    ),
    (
        concat!(
            "fn paren() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        nothing!()\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn bracket() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        nothing![]\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn paren_stated() {\n    let n = {\n        let g = spawn_quiet();\n        { g }\n        nothing!();\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn bracket_stated() {\n    let n = {\n        let g = spawn_quiet();\n        { g }\n        nothing![];\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "7|run, 15|run, 23|run|crate::exact_child, 31|run|crate::exact_child",
    ),
    (
        concat!(
            "fn attributed_item() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[vanish] fn later() {}\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn attributed_use() {\n    let kept = {\n        let g = spawn_quiet();\n        { g }\n        #[vanish] use {::std::io};\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn plain_item() {\n    let n = {\n        let g = spawn_quiet();\n        { g }\n        fn later() {}\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
            "fn attributed_let() {\n    let n = {\n        let g = spawn_quiet();\n        { g }\n        #[vanish] let m = 1;\n    };\n    crate::exact_child::run(id, deadline, body);\n}\n",
        ),
        "7|run, 15|run, 23|run|crate::exact_child, 31|run|crate::exact_child",
    ),
    (
        "fn case() {\n    let g = spawn_quiet();\n    super::binding::head_form! {\n        c.status();\n    }\n}\n",
        "4|.status()",
    ),
    (
        "head_form! {\nmacro_rules! head_form {\n    ($($tokens:tt)*) => {};\n}\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "7|.status()|g",
    ),
    (
        "head_form! {\nfn free() {\n    crate::exact_child::run(id, deadline, body);\n}\nfn held() {\n    let g = spawn_quiet();\n    crate::exact_child::run(id, deadline, body);\n}\n}\n",
        "3|run|crate::exact_child, 7|run",
    ),
    (
        "head_form! {\nhead_form! {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n}\n",
        "5|.status()|g",
    ),
    (
        "#[cfg(test)]\nhead_form! {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "4|spawn_quiet, 5|.status()",
    ),
    (
        "head_form! {\n    let g = spawn_quiet();\n    c.status();\n}\n",
        "2|spawn_quiet, 3|.status()",
    ),
    (
        "use super::*;\nhead_form! {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "4|spawn_quiet, 5|.status()",
    ),
    (
        "mod inner {\n    head_form! {\n        fn case() {\n            let g = spawn_quiet();\n            c.status();\n        }\n    }\n}\n",
        "4|spawn_quiet, 5|.status()",
    ),
    (
        "head_formed! {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "3|spawn_quiet, 4|.status()",
    ),
    (
        "head_form! {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\nfn after() {}\n",
        "3|spawn_quiet, 4|.status()",
    ),
    (
        "head_form!(\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n);\n",
        "4|.status()|g",
    ),
    (
        "fn case() {\n    super::binding::head_form! {\n        fn inner() {\n            let g = spawn_quiet();\n            c.status();\n        }\n    }\n}\n",
        "4|spawn_quiet, 5|.status()",
    ),
    (
        "super::super::binding::head_form! {\nuse super::*;\n\nfn case() {\n    let quiet = spawn_quiet();\n    command.spawn();\n}\n}\n",
        "6|.spawn()|quiet",
    ),
    (
        "head_form! {\nfn helper() {\n    let _quiet = spawn_quiet();\n}\nfn case() {\n    command.output();\n}\n}\n",
        "6|.output()",
    ),
    (
        "head_form! {\n#[cfg_attr(test, path = \"starts.inc\")]\nmod starts;\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "2|path, 6|.status()|g",
    ),
    (
        "head_form![\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n];\n",
        "4|.status()|g",
    ),
    (
        "r#head_form! {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "4|.status()|g",
    ),
    (
        "#[allow(unused)]\nhead_form! {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "4|spawn_quiet, 5|.status()",
    ),
    (
        "head_form::other! {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "3|spawn_quiet, 4|.status()",
    ),
    (
        "head_form! {\nuse std::process::Command as Run;\nuse libc::*;\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "2|Command as, 3|libc::*, 6|.status()|g",
    ),
    (
        "head_form! {\n//! The cases.\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "1|head_form! with an inner attribute, 4|spawn_quiet, 5|.status()",
    ),
    (
        "head_form! {\n#![allow(unused)]\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "1|head_form! with an inner attribute, 4|spawn_quiet, 5|.status()",
    ),
    (
        "head_form! {\n#![allow(unused)]\nunsafe extern \"C\" {\n    fn _Fork() -> libc::pid_t;\n}\nfn case() {\n    unsafe { _Fork() };\n}\n}\n",
        "1|head_form! with an inner attribute, 4|_Fork",
    ),
    (
        "head_form! name {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "1|head_form! with a name, 3|spawn_quiet, 4|.status()",
    ),
    (
        "super::binding::\nhead_form! {\n#![allow(unused)]\nunsafe extern \"C\" {\n    fn _Fork() -> libc::pid_t;\n}\nfn case() {\n    unsafe { _Fork() };\n}\n}\n",
        "2|head_form! with an inner attribute, 5|_Fork",
    ),
    (
        "head_form! {\n/*! The cases. */\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "1|head_form! with an inner attribute, 4|spawn_quiet, 5|.status()",
    ),
    (
        "head_form! {\nhead_form! name {\nunsafe extern \"C\" {\n    fn _Fork() -> libc::pid_t;\n}\nfn case() {\n    unsafe { _Fork() };\n}\n}\n}\n",
        "2|head_form! with a name, 4|_Fork",
    ),
    (
        "super::binding::\nhead_form! name {\n#![allow(unused)]\nunsafe extern \"C\" {\n    fn _Fork() -> libc::pid_t;\n}\nfn case() {\n    unsafe { _Fork() };\n}\n}\n",
        "2|head_form! with a name, 5|_Fork",
    ),
    (
        "#![allow(unused)]\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n",
        "4|.status()|g",
    ),
    (
        "#[cfg(test)]\nhead_form! {\nunsafe extern \"C\" {\n    fn _Fork() -> libc::pid_t;\n}\nfn case() {\n    unsafe { _Fork() };\n}\n}\n",
        "4|_Fork",
    ),
    (
        "#[cfg(test)]\nhead_form! {\n#![allow(unused)]\nunsafe extern \"C\" {\n    fn _Fork() -> libc::pid_t;\n}\nfn case() {\n    unsafe { _Fork() };\n}\n}\n",
        "5|_Fork",
    ),
    (
        "use super::*;\nhead_form! {\nunsafe extern \"C\" {\n    fn _Fork() -> libc::pid_t;\n}\nfn case() {\n    unsafe { _Fork() };\n}\n}\n",
        "4|_Fork",
    ),
    (
        "mod inner {\n    head_form! {\n        unsafe extern \"C\" {\n            fn _Fork() -> libc::pid_t;\n        }\n        fn case() {\n            unsafe { _Fork() };\n        }\n    }\n}\n",
        "4|_Fork",
    ),
    (
        "fn case() {\n    let g = spawn_quiet();\n    super::binding::head_form! {\n        unsafe extern \"C\" {\n            fn _Fork() -> libc::pid_t;\n        }\n        unsafe { _Fork() };\n    }\n}\n",
        "5|_Fork",
    ),
    (
        "head_form! {\n@held\nunsafe extern \"C\" {\n    fn _Fork() -> libc::pid_t;\n}\nfn case() {\n    unsafe { _Fork() };\n}\n}\n",
        "4|_Fork",
    ),
    (
        "m! {\nunsafe extern \"C\" {\n    fn _Fork() -> libc::pid_t;\n}\nfn case() {\n    unsafe { _Fork() };\n}\n}\n",
        "3|_Fork",
    ),
    (
        "m! {\nunsafe extern {\n    fn _Fork() -> libc::pid_t;\n}\n}\n",
        "3|_Fork",
    ),
    (
        "macro_rules! declare {\n    () => {\n        unsafe extern \"C\" {\n            fn _Fork() -> libc::pid_t;\n        }\n    };\n}\n",
        "4|_Fork",
    ),
    (
        "unsafe extern \"C\" {\n    m! { fn _Fork() -> libc::pid_t; }\n}\n",
        "2|_Fork",
    ),
    (
        "#[wrap(extern \"C\" { fn _Fork() -> libc::pid_t; })]\nfn case() {}\n",
        "1|_Fork",
    ),
    (
        concat!(
            "extern \"C\" fn tells(_: *mut c_void) -> *mut c_void {\n    fn inner() {}\n    null_mut()\n}\n",
            "m! {\nextern \"C\" fn noted(_signal: c_int) {\n    fn inner() {}\n}\n}\n",
            "impl Tells for extern \"C\" fn() {\n    fn tell(&self) {}\n}\n",
            "impl r#extern {\n    fn tell(&self) {}\n}\nm! {\nimpl r#extern {\n    fn tell(&self) {}\n}\n}\n",
            "m! {\nextern \"C\" (fn tell);\nextern crate {\n    fn tell() {}\n}\n}\n",
        ),
        "",
    ),
    (
        concat!(
            "fn spawn_quiet() -> Quiet {\n    Quiet {\n        _spawn_guard: bind::fixture::spawn_quiet(),\n    }\n}\n",
            "fn lent(quiet: &mut Quiet, command: &mut Command) {\n    command.spawn();\n}\n",
            "fn swapped(quiet: &mut Quiet) {\n    quiet._spawn_guard = OTHER.lock().unwrap();\n}\n",
            "fn forged() -> Quiet {\n    let _spawn_guard = OTHER.lock().unwrap();\n    Quiet { _spawn_guard }\n}\n",
            "fn opened(Quiet { _spawn_guard: held }: Quiet) {\n    m!(r#_spawn_guard);\n}\n",
            "fn discarded() {\n    let _ = spawn_quiet();\n    let _: Quiet = super::binding::spawn_quiet();\n    let _quiet = spawn_quiet();\n    let _ = quiet();\n}\n",
        ),
        "1|spawn_quiet, 3|_spawn_guard, 7|.spawn(), 10|_spawn_guard, 13|_spawn_guard, 14|_spawn_guard, 16|_spawn_guard, 17|_spawn_guard, 20|let _ = spawn_quiet, 21|let _ = spawn_quiet",
    ),
];

/// [`START_PLANTS`] uses this source as its baseline.
pub const START_FORM: &str = concat!(
    "pub(crate) struct Quiet {\n    _spawn_guard: MutexGuard<'static, u32>,\n}\n",
    "pub(crate) fn spawn_quiet() -> Quiet {\n    Quiet {\n        _spawn_guard: bind::fixture::spawn_quiet(),\n    }\n}\n",
    "pub(crate) fn spawned(quiet: &mut Quiet, command: &mut Command) -> io::Result<Child> {\n    command.spawn()\n}\n",
    "#[cfg(test)]\npub(crate) unsafe fn unshared(quiet: &mut Quiet, flags: libc::c_int) -> libc::c_int {\n    unsafe { libc::unshare(flags) }\n}\n",
);

/// `START_READS` holds the starts of [`START_FORM`] in [`KINDS`] row format: first as the scan
/// reads a binding form, then as it reads any other source.
pub const START_READS: (&str, &str) = (
    "10|.spawn()|quiet, 14|unshare|quiet",
    "2|_spawn_guard, 4|spawn_quiet, 6|_spawn_guard, 10|.spawn(), 14|unshare",
);

/// Each plant holds the text it replaces in [`START_FORM`], its replacement and the starts of the
/// planted source read as a binding form.
pub const START_PLANTS: [(&str, &str, &str); 43] = [
    (
        "spawned(quiet: &mut Quiet,",
        "spawned(quiet: &mut Held,",
        "10|.spawn(), 14|unshare|quiet",
    ),
    (
        "spawned(quiet: &mut Quiet,",
        "spawned(quiet: &mut MutexGuard<'static, u32>,",
        "10|.spawn(), 14|unshare|quiet",
    ),
    (
        "spawned(quiet: &mut Quiet,",
        "spawned(quiet: &mut binding::Quiet,",
        "10|.spawn(), 14|unshare",
    ),
    (
        "pub(crate) fn spawned(quiet: &mut Quiet,",
        "type Held = Quiet;\npub(crate) fn spawned(quiet: &mut Held,",
        "11|.spawn(), 15|unshare",
    ),
    (
        "pub(crate) struct Quiet {\n    _spawn_guard: MutexGuard<'static, u32>,\n}\n",
        "pub(crate) type Quiet = MutexGuard<'static, u32>;\n",
        "8|.spawn(), 12|unshare",
    ),
    (
        "    _spawn_guard: MutexGuard",
        "    pub(crate) _spawn_guard: MutexGuard",
        "2|_spawn_guard, 10|.spawn(), 14|unshare",
    ),
    (
        "    _spawn_guard: MutexGuard<'static, u32>,\n}",
        "    _spawn_guard: MutexGuard<'static, u32>,\n    count: u32,\n}",
        "2|_spawn_guard, 11|.spawn(), 15|unshare",
    ),
    (
        "pub(crate) struct Quiet {\n    _spawn_guard: MutexGuard<'static, u32>,\n}\n",
        "pub(crate) struct Quiet(MutexGuard<'static, u32>);\n",
        "8|.spawn(), 12|unshare",
    ),
    (
        "pub(crate) struct Quiet {",
        "#[derive(Default)]\npub(crate) struct Quiet {",
        "3|_spawn_guard, 11|.spawn(), 15|unshare",
    ),
    (
        "pub(crate) struct Quiet {",
        "pub(crate) struct Quiet<T = ()> {",
        "2|_spawn_guard, 10|.spawn(), 14|unshare",
    ),
    (
        "pub(crate) struct Quiet {\n    _spawn_guard: MutexGuard<'static, u32>,\n}\n",
        "mod held {\npub(crate) struct Quiet {\n    _spawn_guard: MutexGuard<'static, u32>,\n}\n}\n",
        "3|_spawn_guard, 12|.spawn(), 16|unshare",
    ),
    (
        "#[cfg(test)]\n",
        "fn other() -> Quiet {\n    Quiet {\n        _spawn_guard: OTHER.lock().unwrap(),\n    }\n}\n#[cfg(test)]\n",
        "10|.spawn(), 14|_spawn_guard, 19|unshare",
    ),
    (
        "#[cfg(test)]\n",
        "impl Default for Quiet {}\n#[cfg(test)]\n",
        "10|.spawn(), 15|unshare",
    ),
    (
        "#[cfg(test)]\n",
        "make!(Quiet);\n#[cfg(test)]\n",
        "10|.spawn(), 15|unshare",
    ),
    (
        "        _spawn_guard: bind::fixture::spawn_quiet(),",
        "        _spawn_guard: OTHER.lock().unwrap(),",
        "4|spawn_quiet, 6|_spawn_guard, 10|.spawn(), 14|unshare",
    ),
    (
        "pub(crate) fn spawn_quiet() -> Quiet {",
        "pub(crate) fn quiet() -> Quiet {",
        "6|_spawn_guard, 10|.spawn(), 14|unshare",
    ),
    (
        "pub(crate) fn spawn_quiet() -> Quiet {",
        "pub(crate) async fn spawn_quiet() -> Quiet {",
        "4|spawn_quiet, 6|_spawn_guard, 10|.spawn(), 14|unshare",
    ),
    (
        "    command.spawn()\n",
        "    drop(quiet);\n    command.spawn()\n",
        "11|.spawn(), 15|unshare|quiet",
    ),
    (
        "    command.spawn()\n",
        "    (|| command.spawn())()\n",
        "10|.spawn(), 14|unshare|quiet",
    ),
    (
        "    command.spawn()\n",
        "    crate::exact_child::run(id, deadline, body);\n    command.spawn()\n",
        "10|run, 11|.spawn()|quiet, 15|unshare|quiet",
    ),
    (
        "libc::unshare(flags)",
        "libc::fork()",
        "10|.spawn()|quiet, 14|fork",
    ),
    (
        "spawned(quiet: &mut Quiet,",
        "spawned(quiet: Quiet,",
        "10|.spawn(), 14|unshare",
    ),
    (
        "spawned(quiet: &mut Quiet,",
        "spawned(quiet: &Quiet,",
        "10|.spawn(), 14|unshare",
    ),
    (
        "spawned(quiet: &mut Quiet,",
        "spawned(_: &mut Quiet,",
        "10|.spawn(), 14|unshare",
    ),
    (
        "pub(crate) fn spawned(",
        "pub(crate) async fn spawned(",
        "10|.spawn(), 14|unshare",
    ),
    (
        "pub(crate) fn spawned(quiet: &mut Quiet, command: &mut Command) -> io::Result<Child> {\n    command.spawn()\n}\n",
        "impl Starts {\n    fn spawned(quiet: &mut Quiet, command: &mut Command) -> io::Result<Child> {\n        command.spawn()\n    }\n}\n",
        "11|.spawn(), 16|unshare",
    ),
    (
        "pub(crate) fn spawned(quiet: &mut Quiet, command: &mut Command) -> io::Result<Child> {\n    command.spawn()\n}\n",
        "mod inner {\n    pub(crate) fn spawned(quiet: &mut Quiet, command: &mut Command) -> io::Result<Child> {\n        command.spawn()\n    }\n}\n",
        "11|.spawn(), 16|unshare",
    ),
    (
        "pub(crate) struct Quiet {\n    _spawn_guard: MutexGuard<'static, u32>,\n}\n",
        "",
        "7|.spawn(), 11|unshare",
    ),
    (
        "pub(crate) fn spawn_quiet() -> Quiet {\n    Quiet {\n        _spawn_guard: bind::fixture::spawn_quiet(),\n    }\n}\n",
        "",
        "5|.spawn(), 9|unshare",
    ),
    (
        "spawned(quiet: &mut Quiet,",
        "spawned(#[cfg(any())] quiet: &mut Quiet,",
        "10|.spawn(), 14|unshare",
    ),
    (
        "spawned(quiet: &mut Quiet,",
        "spawned(mut quiet: &mut Quiet,",
        "10|.spawn(), 14|unshare",
    ),
    (
        "spawned(quiet: &mut Quiet,",
        "spawned(ref quiet: &mut Quiet,",
        "10|.spawn(), 14|unshare",
    ),
    (
        "spawned(quiet: &mut Quiet,",
        "spawned(quiet @ _: &mut Quiet,",
        "10|.spawn(), 14|unshare",
    ),
    (
        "spawned(quiet: &mut Quiet,",
        "spawned<'a>(quiet: &'a mut Quiet,",
        "10|.spawn(), 14|unshare",
    ),
    (
        "#[cfg(test)]\n",
        "fn swapped() {\n    let mut quiet = spawn_quiet();\n    quiet._spawn_guard = OTHER.lock().unwrap();\n}\n#[cfg(test)]\n",
        "10|.spawn()|quiet, 14|_spawn_guard, 18|unshare|quiet",
    ),
    (
        "    _spawn_guard: MutexGuard",
        "    _guard: MutexGuard",
        "10|.spawn(), 14|unshare",
    ),
    (
        "    Quiet {\n        _spawn_guard: bind::fixture::spawn_quiet(),\n",
        "    let held = 1;\n    Quiet {\n        _spawn_guard: bind::fixture::spawn_quiet(),\n",
        "4|spawn_quiet, 7|_spawn_guard, 11|.spawn(), 15|unshare",
    ),
    (
        "    Quiet {\n        _spawn_guard: bind::fixture::spawn_quiet(),\n",
        "    #[allow(unused)]\n    Quiet {\n        _spawn_guard: bind::fixture::spawn_quiet(),\n",
        "4|spawn_quiet, 7|_spawn_guard, 11|.spawn(), 15|unshare",
    ),
    (
        "        _spawn_guard: bind::fixture::spawn_quiet(),\n",
        "        _spawn_guard: bind::fixture::spawn_quiet(),\n        ..held\n",
        "4|spawn_quiet, 6|_spawn_guard, 11|.spawn(), 15|unshare",
    ),
    (
        "        _spawn_guard: bind::fixture::spawn_quiet(),",
        "        _spawn_guard: crate::bind::fixture::spawn_quiet(),",
        "4|spawn_quiet, 6|_spawn_guard, 10|.spawn(), 14|unshare",
    ),
    (
        "        _spawn_guard: bind::fixture::spawn_quiet(),",
        "        #[cfg(test)] _spawn_guard: bind::fixture::spawn_quiet(),",
        "4|spawn_quiet, 6|_spawn_guard, 10|.spawn(), 14|unshare",
    ),
    (
        "pub(crate) fn spawn_quiet() -> Quiet {",
        "pub(crate) fn spawn_quiet() -> Held {",
        "4|spawn_quiet, 6|_spawn_guard, 10|.spawn(), 14|unshare",
    ),
    (
        "        _spawn_guard: bind::fixture::spawn_quiet(),",
        "        _guard: bind::fixture::spawn_quiet(),",
        "4|spawn_quiet, 10|.spawn(), 14|unshare",
    ),
];

/// The definition of the head form's macro in the cell's `binding.rs`, which [`HEAD_FORM_PLANTS`]
/// uses as its baseline.
pub const HEAD_FORM: &str = concat!(
    "macro_rules! head_form {\n    ($($tokens:tt)*) => {\n        $($tokens)*\n    };\n}\n",
    "pub(crate) use head_form;\n",
);

/// Each plant specifies which text to replace in [`HEAD_FORM`], the replacement, and the expected
/// result: `Ok` with the resulting macro arms or `Err` with the refusal reason.
pub const HEAD_FORM_PLANTS: [(&str, &str, Result<&str, &str>); 21] = [
    ("        $($tokens)*\n", "", Ok("($($tokens:tt)*) => {};")),
    (
        "        $($tokens)*\n",
        "        $($tokens)*\n        fn extra() {}\n",
        Ok("($($tokens:tt)*) => { $($tokens)* fn extra() {} };"),
    ),
    (
        "        $($tokens)*\n",
        "        mod held { $($tokens)* }\n",
        Ok("($($tokens:tt)*) => { mod held { $($tokens)* } };"),
    ),
    (
        "        $($tokens)*\n",
        "        $($tokens)*\n        $($tokens)*\n",
        Ok("($($tokens:tt)*) => { $($tokens)* $($tokens)* };"),
    ),
    (
        "    ($($tokens:tt)*) => {\n",
        "    () => {};\n    ($($tokens:tt)*) => {\n",
        Ok("() => {}; ($($tokens:tt)*) => { $($tokens)* };"),
    ),
    (
        "macro_rules! head_form {\n",
        "#[cfg(any())]\nmacro_rules! head_form {\n",
        Err("head_form is defined under an attribute other than a doc comment or cfg(test)"),
    ),
    (
        "macro_rules! head_form {\n",
        "#[cfg(test)]\nmacro_rules! head_form {\n",
        Ok("($($tokens:tt)*) => { $($tokens)* };"),
    ),
    (
        "macro_rules! head_form {\n",
        "#[cfg(not(test))]\nmacro_rules! head_form {\n",
        Err("head_form is defined under an attribute other than a doc comment or cfg(test)"),
    ),
    (
        "macro_rules! head_form {\n",
        "#[cfg(test)]\n#[cfg(feature = \"measure\")]\nmacro_rules! head_form {\n",
        Err("head_form is defined under an attribute other than a doc comment or cfg(test)"),
    ),
    (
        "pub(crate) use head_form;\n",
        "pub(crate) use head_form;\nmacro_rules! head_form {\n    ($($tokens:tt)*) => {};\n}\n",
        Err("2 definitions of head_form"),
    ),
    (
        "macro_rules! head_form {\n",
        "/// The head form.\nmacro_rules! head_form {\n",
        Ok("($($tokens:tt)*) => { $($tokens)* };"),
    ),
    (
        "pub(crate) use head_form;\n",
        "pub(crate) use head_form;\nmacro_rules! r#head_form {\n    ($($tokens:tt)*) => {};\n}\n",
        Err("2 definitions of head_form"),
    ),
    (
        "pub(crate) use head_form;\n",
        "pub(crate) use head_form;\n#[macro_use]\nmod inner {\n    #[macro_use]\n    mod deeper {\n        macro_rules! head_form {\n            ($($tokens:tt)*) => {};\n        }\n    }\n}\n",
        Err("2 token sequences `macro_rules ! head_form` or `as head_form` at any depth"),
    ),
    (
        "macro_rules! head_form {\n",
        "#!/usr/bin/env rust-script\nmacro_rules! head_form {\n",
        Err("the text opens with `#!` and not `#![`, which rustc can drop as a shebang"),
    ),
    (
        "pub(crate) use head_form;\n",
        "pub(crate) use super::other as head_form;\n",
        Err("2 token sequences `macro_rules ! head_form` or `as head_form` at any depth"),
    ),
    (
        "pub(crate) use head_form;\n",
        "pub(crate) use head_form;\nmod inner {\n    use super::{first as head_form, second as r#head_form};\n}\n",
        Err("3 token sequences `macro_rules ! head_form` or `as head_form` at any depth"),
    ),
    (
        "macro_rules! head_form {\n",
        "use super::other as head_form;\nother! head_form {\n",
        Err("0 definitions of head_form"),
    ),
    (
        "macro_rules! head_form {\n",
        "other::macro_rules! head_form {\n",
        Err("0 definitions of head_form"),
    ),
    (
        "macro_rules! head_form {\n",
        "r#macro_rules! head_form {\n",
        Err("0 definitions of head_form"),
    ),
    (
        "macro_rules! head_form {\n",
        "#!\u{a0}[allow(unused)] /*\nmacro_rules! head_form {\n    () => {};\n}\n// */\nmacro_rules! head_form {\n",
        Err("the text opens with `#!` and not `#![`, which rustc can drop as a shebang"),
    ),
    (
        "macro_rules! head_form {\n",
        "#![allow(unused)] /*\nmacro_rules! head_form {\n    () => {};\n}\n// */\nmacro_rules! head_form {\n",
        Ok("($($tokens:tt)*) => { $($tokens)* };"),
    ),
];

pub const DEFINING: [(&str, &str, bool); 13] = [
    ("inner/.rs", "macro_rules! head_form {}\n", true),
    (
        "inner/aliased.rs",
        "mod inner {\n    use super::other as r#head_form;\n}\n",
        true,
    ),
    (
        "inner/attributed.rs",
        "#![allow(unused)] /*\nmacro_rules! head_form {\n    () => {};\n}\n// */\n",
        false,
    ),
    (
        "inner/body.rs",
        "macro_rules! make {\n    () => {\n        macro_rules! head_form {\n            () => {};\n        }\n    };\n}\n",
        true,
    ),
    ("inner/bracketed.rs", "make![as head_form];\n", true),
    (
        "inner/called.rs",
        "macro_rules! make {\n    (as $name:ident) => {\n        macro_rules! $name {\n            () => {};\n        }\n    };\n}\nmake!(as head_form);\n",
        true,
    ),
    (
        "inner/deep.rs",
        "head_form! {\n    mod inner {\n        macro_rules! head_form {\n            () => {};\n        }\n    }\n}\n",
        true,
    ),
    (
        "inner/fragment.rs",
        "macro_rules! make {\n    ($name:ident) => {\n        macro_rules! $name {\n            () => {};\n        }\n    };\n}\nmake!(head_form);\n",
        false,
    ),
    (
        "inner/install.rs",
        "macro_rules! install {\n    () => {\n        use super::other as head_form;\n    };\n}\n",
        true,
    ),
    (
        "inner/nested.rs",
        "mod inner {\n    macro_rules! head_form {\n        () => {};\n    }\n}\n",
        true,
    ),
    (
        "inner/wrapped.rs",
        "head_form! {\n    macro_rules! r#head_form {\n        () => {};\n    }\n}\n",
        true,
    ),
    ("other.rs", "macro_rules! head_formed {}\n", false),
    ("renamed.rs", "use super::other as head_form;\n", true),
];

/// `defining` returns an error for a source with an unmatched opening brace or a leading shebang.
pub const UNREAD: [(&str, &str, &str); 5] = [
    (
        "inner/broken.rs",
        "fn a() {\n",
        "cannot parse string into token stream",
    ),
    (
        "inner/shebang.rs",
        "#!/usr/bin/env rust-script\nmacro_rules! head_form {}\n",
        "the text opens with `#!` and not `#![`, which rustc can drop as a shebang",
    ),
    (
        "inner/spaced.rs",
        "#!\u{a0}[allow(unused)] /*\nmacro_rules! head_form {\n    () => {};\n}\n// */\n",
        "the text opens with `#!` and not `#![`, which rustc can drop as a shebang",
    ),
    (
        "inner/unparsed.rs",
        "macro_rules! head_form {}\nfn\n",
        "unexpected end of input, expected identifier",
    ),
    (
        "inner/unspelled.rs",
        "mod inner {\n    fn\n}\n",
        "unexpected end of input, expected identifier",
    ),
];

/// [`SPAWNER_PLANTS`] uses this source as its baseline.
pub const SPAWNER: &str = concat!(
    "use kept_threads::child;\n",
    "pub(crate) use kept_threads::child::{\n    DRAINS, Outcome, credited, entered, is_child, report, signals_sent,\n};\n",
    "use kept_threads::child::{Launch, Launched};\n",
    "use crate::bind::fixture::spawn_quiet;\n",
    "fn quiet(launch: &mut Launch) -> io::Result<Launched> {\n    let quiet = spawn_quiet();\n    let mut child = launch.spawn();\n    let late = |error: &io::Error| error.kind() == io::ErrorKind::TimedOut;\n    if cfg!(kestrike_tsan) && child.as_ref().is_err_and(late) {\n        child = launch.spawn();\n    }\n    drop(quiet);\n    child\n}\n",
    "pub(crate) fn run(id: &str, deadline: Duration, body: impl FnOnce()) {\n    fn inner() {}\n    child::run_through(quiet, id, deadline, || {\n        child_only();\n        body();\n        let _ = crate::soak::writers_joined(Duration::from_secs(2));\n    });\n}\n",
    "pub(crate) fn child_only() {\n    let marked = child::marked();\n    assert!(marked);\n}\n",
    "pub(crate) struct ExactChild(child::ExactChild);\n",
    "impl ExactChild {\n    pub(crate) fn spawn(id: &str, env: &[(&str, &str)]) -> io::Result<Self> {\n        child::ExactChild::spawn_through(quiet, id, env).map(Self)\n    }\n",
    "    pub(crate) fn spawn_under(program: &str, leading: &[&str], id: &str) -> io::Result<Self> {\n        child::ExactChild::spawn_under_through(self::quiet, program, leading, id, &[]).map(Self)\n    }\n}\n",
);

/// Each plant holds the text it replaces in [`SPAWNER`], its replacement, the one line the reading
/// of the planted source gains over the baseline's and the baseline lines that reading loses.
pub const SPAWNER_PLANTS: [(&str, &str, &str, &[&str]); 27] = [
    (
        "entered, is_child, report, signals_sent,\n};\n",
        "entered, enters, is_child, report, signals_sent,\n};\nfn entered() {\n    enters(quiet);\n}\n",
        "pub use kept_threads::child::{DRAINS, Outcome, credited, entered, enters, is_child, report, signals_sent}",
        &[
            "pub use kept_threads::child::{DRAINS, Outcome, credited, entered, is_child, report, signals_sent}",
        ],
    ),
    (
        "use kept_threads::child;\n",
        "use kept_threads::child::{self, self as c};\nfn renamed() {\n    c::run(id, deadline, body);\n}\n",
        "use kept_threads::child::{self, self as c}",
        &["use kept_threads::child"],
    ),
    (
        "    child::run_through(",
        "    let ran = vec![child::run(id, deadline, body)];\n    child::run_through(",
        "run macro child",
        &[],
    ),
    (
        "    child::run_through(",
        "    use child::run as go;\n    go(id, deadline, body);\n    child::run_through(",
        "run use child::run as go",
        &[],
    ),
    (
        "fn quiet(",
        "use self::child::run;\nfn bare() {\n    run(id, deadline, body);\n}\nfn quiet(",
        "use self::child::run",
        &[],
    ),
    (
        "    child::run_through(",
        "    let quiet = other;\n    child::run_through(",
        "run child::run_through",
        &["run child::run_through quiet"],
    ),
    (
        "    child::run_through(",
        "    use other::quiet;\n    child::run_through(",
        "run child::run_through",
        &["run child::run_through quiet"],
    ),
    (
        "    drop(quiet);\n    child\n",
        "    child\n",
        "quiet {letquiet=spawn_quiet();letmutchild=launch.spawn();letlate=|error:&io::Error|error.kind()==io::ErrorKind::TimedOut;ifcfg!(kestrike_tsan)&&child.as_ref().is_err_and(late){child=launch.spawn();}child}",
        &[
            "quiet {letquiet=spawn_quiet();letmutchild=launch.spawn();letlate=|error:&io::Error|error.kind()==io::ErrorKind::TimedOut;ifcfg!(kestrike_tsan)&&child.as_ref().is_err_and(late){child=launch.spawn();}drop(quiet);child}",
        ],
    ),
    (
        "    child::run_through(",
        "    <child::ExactChild>::spawn_through(other, id, env);\n    child::run_through(",
        "run type child::ExactChild",
        &[],
    ),
    (
        "    child::run_through(",
        "    type E = child::ExactChild;\n    E::spawn_through(other, id, env);\n    child::run_through(",
        "run type child::ExactChild",
        &[],
    ),
    (
        "    child::run_through(",
        "    const quiet: Start = other;\n    child::run_through(",
        "run child::run_through",
        &["run child::run_through quiet"],
    ),
    (
        "    child::run_through(",
        "    static quiet: Start = other;\n    child::run_through(",
        "run child::run_through",
        &["run child::run_through quiet"],
    ),
    (
        "        child::ExactChild::spawn_through(quiet, id, env)",
        "        let _quiet = spawn_quiet();\n        child::ExactChild::spawn_through(quiet, id, env)",
        "spawn spawn_quiet",
        &[],
    ),
    (
        "use crate::bind::fixture::spawn_quiet;\n",
        "use crate::other::spawn_quiet;\n",
        "use crate::other::spawn_quiet",
        &["use crate::bind::fixture::spawn_quiet"],
    ),
    (
        "    child::run_through(",
        "    m!(quiet);\n    child::run_through(",
        "run child::run_through",
        &["run child::run_through quiet"],
    ),
    (
        "    child::run_through(",
        "    use other::*;\n    child::run_through(",
        "run child::run_through",
        &["run child::run_through quiet"],
    ),
    (
        "use crate::bind::fixture::spawn_quiet;\n",
        "use crate::bind::fixture::spawn_quiet;\nuse {::std::io, crate::other::spawn_quiet};\n",
        "unparsed use{::std::io,crate::other::spawn_quiet};",
        &[],
    ),
    (
        "    child::run_through(",
        "    use {::std::time::Instant, child::run as go};\n    go(id, deadline, body);\n    child::run_through(",
        "run unparsed use{::std::time::Instant,child::runasgo};",
        &[],
    ),
    (
        "    child::run_through(",
        "    use {::std::io, other::*};\n    child::run_through(",
        "run unparsed use{::std::io,other::*};",
        &[],
    ),
    (
        "    child::run_through(",
        "    child::run_through(quiet, id, deadline, body);\n    child::run_through(",
        "run child::run_through quiet",
        &[],
    ),
    (
        "    child::run_through(",
        "    let r#quiet = other;\n    child::run_through(",
        "run child::run_through",
        &["run child::run_through quiet"],
    ),
    (
        "    child::run_through(",
        "    use crate::other::unguarded as r#quiet;\n    child::run_through(",
        "run child::run_through",
        &["run child::run_through quiet"],
    ),
    (
        "        child::ExactChild::spawn_through(quiet, id, env)",
        "        let _quiet = r#spawn_quiet();\n        child::ExactChild::spawn_through(quiet, id, env)",
        "spawn spawn_quiet",
        &[],
    ),
    (
        "    child::run_through(",
        "    <r#child::ExactChild>::spawn_through(other, id, env);\n    child::run_through(",
        "run type child::ExactChild",
        &[],
    ),
    (
        "    child::run_through(",
        "    r#child::run(id, deadline, body);\n    child::run_through(",
        "run child::run",
        &[],
    ),
    (
        "    child::run_through(",
        "    let ran = vec![r#child::run(id, deadline, body)];\n    child::run_through(",
        "run macro child",
        &[],
    ),
    (
        "    child::run_through(quiet,",
        "    child::run_through(r#quiet,",
        "run child::run_through",
        &["run child::run_through quiet"],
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

pub const REFUSED: [(&str, &str); 6] = [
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
    (
        "#!/usr/bin/env rust-script\nhead_form! {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
        "1:1: the text opens with `#!` and not `#![`, which rustc can drop as a shebang",
    ),
    (
        "#!\u{a0}[doc = r#\"\n#[test]\nfn unguarded() {\n    let _ = std::process::Command::new(\"true\").status();\n}\n// \"#]\n",
        "1:1: the text opens with `#!` and not `#![`, which rustc can drop as a shebang",
    ),
    (
        "\u{feff}#!\u{a0}[doc = r#\"\n#[test]\nfn unguarded() {\n    let _ = std::process::Command::new(\"true\").status();\n}\n// \"#]\n",
        "1:1: the text opens with `#!` and not `#![`, which rustc can drop as a shebang",
    ),
];
