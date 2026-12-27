use super::planted_trees;
use super::rows::{FUNCTIONS, KINDS, REFUSED, START_FORM, START_PLANTS, START_READS};
use super::scan::{Start, form_starts, parsed, starts};

#[test]
fn the_start_scan_reports_each_planted_start_outside_a_live_guard_with_its_line() {
    type Read = &'static [(usize, &'static str, bool)];
    let none: Read = &[];
    let planted: [(&str, Read); 124] = [
        (
            "fn case() {\n    let child = Command::new(\"true\").spawn();\n}\n",
            &[(2, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    let child = command.spawn();\n    drop(quiet);\n}\n",
            &[(3, ".spawn()", true)],
        ),
        (
            "fn helper() {\n    let _quiet = spawn_quiet();\n}\nfn case() {\n    command.output();\n}\n",
            &[(5, ".output()", false)],
        ),
        (
            "fn case() {\n    command.status();\n    let _quiet = spawn_quiet();\n}\n",
            &[(2, ".status()", false)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    drop(quiet);\n    command.spawn();\n}\n",
            &[(4, ".spawn()", false)],
        ),
        (
            "fn case() {\n    {\n        let _quiet = spawn_quiet();\n    }\n    command.spawn();\n}\n",
            &[(5, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let _ = spawn_quiet();\n    command.spawn();\n}\n",
            &[(2, "let _ = spawn_quiet", false), (3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    use super::binding::spawn_quiet;\n    command.spawn();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    drop(quiet);\n    let _quiet = spawn_quiet();\n    command.spawn();\n}\n",
            &[(5, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let alone = move || unsafe { libc::unshare(libc::CLONE_FILES) };\n}\n",
            &[(2, "unshare", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let alone = move || unsafe { libc::unshare(libc::CLONE_FILES) };\n}\n",
            &[(3, "unshare", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    fn inner() {\n        command.spawn();\n    }\n}\n",
            &[(4, ".spawn()", false)],
        ),
        (
            "fn case() {\n    fn inner() {\n        let _quiet = spawn_quiet();\n    }\n    command.spawn();\n}\n",
            &[(5, ".spawn()", false)],
        ),
        (
            "fn case(run: fn() -> bool, bytes: [u8; 4]) {\n    let _quiet = spawn_quiet();\n    command.spawn();\n}\n",
            &[(3, ".spawn()", true)],
        ),
        (
            "fn case(bytes: [u8; { 4 }]) {\n    let _quiet = spawn_quiet();\n    command.spawn();\n}\n",
            &[(3, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    fn inner(bytes: [u8; { 4 }]) {\n        command.spawn();\n    }\n}\n",
            &[(4, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    fn inner(_: [u8; { const fn len() -> usize { 4 } len() }]) {\n        command.status();\n    }\n    command.spawn();\n}\n",
            &[(4, ".status()", false), (6, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let run: fn() = if fast {\n        command.spawn();\n        quick\n    } else {\n        slow\n    };\n}\n",
            &[(4, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    trait Runs {\n        fn run(&self);\n    }\n    unsafe {\n        libc::fork();\n    }\n}\n",
            &[(7, "fork", false)],
        ),
        (
            "fn case() -> [u8; 4] {\n    let _quiet = spawn_quiet();\n    command.spawn();\n    [0; 4]\n}\n",
            &[(3, ".spawn()", true)],
        ),
        (
            "trait Runs {\n    fn run(&self);\n}\nimpl Runs for Case {\n    fn run(&self) {\n        Command::status(&mut command);\n    }\n}\n",
            &[(6, "status", false)],
        ),
        (
            "fn case() {\n    <Command>::status(&mut command);\n}\n",
            &[(2, "status", false)],
        ),
        (
            "use std::process::Command as Run;\n",
            &[(1, "Command as", false)],
        ),
        ("use libc::fork;\n", &[(1, "fork", false)]),
        ("use libc::{c_int, system};\n", &[(1, "libc::{", false)]),
        ("use libc::*;\n", &[(1, "libc::*", false)]),
        (
            "fn case() {\n    unsafe { libc::syscall(libc::SYS_clone3, 0, 0) };\n    unsafe { libc::system(line) };\n}\n",
            &[
                (2, "syscall", false),
                (2, "SYS_clone3", false),
                (3, "libc::system", false),
            ],
        ),
        (
            "fn case() {\n    unsafe { libc::forkpty(a, b, c, d) };\n    unsafe { libc::close_range(3, 9, libc::CLOSE_RANGE_UNSHARE as _) };\n}\n",
            &[(2, "forkpty", false), (3, "close_range", false)],
        ),
        (
            "use kept_threads::child::ExactChild;\nfn case() {\n    kept_threads::child::run(ID, LIMIT, body);\n}\n",
            &[(1, "kept_threads", false), (3, "kept_threads", false)],
        ),
        (
            "fn case() {\n    vfork();\n    posix_spawn();\n    posix_spawnp();\n    popen();\n    libc::clone();\n    libc::daemon();\n    SYS_clone;\n    SYS_fork;\n    SYS_vfork;\n    SYS_unshare;\n    SYS_close_range;\n}\n",
            &[
                (2, "vfork", false),
                (3, "posix_spawn", false),
                (4, "posix_spawnp", false),
                (5, "popen", false),
                (6, "libc::clone", false),
                (7, "libc::daemon", false),
                (8, "SYS_clone", false),
                (9, "SYS_fork", false),
                (10, "SYS_vfork", false),
                (11, "SYS_unshare", false),
                (12, "SYS_close_range", false),
            ],
        ),
        (
            "fn case() {\n    std::thread::spawn(|| ());\n    scope.spawn(move || ());\n    let copy = name.clone();\n}\n",
            none,
        ),
        (
            "// command.spawn()\nconst TEXT: &str = \"libc::fork()\";\n",
            none,
        ),
        (
            "type Run = std::process::Command;\nfn case() {\n    Run::spawn(&mut command);\n}\n",
            &[(1, "type Command", false), (3, "spawn", false)],
        ),
        (
            "fn case() {\n    let make = || spawn_quiet();\n    command.spawn();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let held = *spawn_quiet();\n    command.spawn();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let count = spawn_quiet().clone();\n    command.spawn();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    use std::process::Command as Run;\n    use libc::{c_int, system};\n    use libc::*;\n    use kept_threads::child::ExactChild;\n    command.spawn();\n    drop(quiet);\n    unsafe { system(line) };\n}\n",
            &[
                (3, "Command as", false),
                (4, "libc::{", false),
                (5, "libc::*", false),
                (6, "kept_threads", false),
                (7, ".spawn()", true),
            ],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let _quiet = spawn_quiet();\n    move || command.spawn()\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    let run = || command.spawn();\n    drop(quiet);\n    run();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    std::thread::spawn(move || command.spawn());\n    command.spawn();\n}\n",
            &[(3, ".spawn()", false), (4, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let run = move || {\n        let _quiet = spawn_quiet();\n        command.spawn();\n    };\n    command.status();\n}\n",
            &[(4, ".spawn()", true), (6, ".status()", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let run = move || -> Result<(), String> {\n        command.spawn();\n        Ok(())\n    };\n    command.output();\n}\n",
            &[(4, ".spawn()", false), (7, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    walk(&mut |first, second| command.spawn());\n    let run = || cast::<A, B>(command.status());\n    command.output();\n}\n",
            &[
                (3, ".spawn()", false),
                (4, ".status()", false),
                (5, ".output()", true),
            ],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let both = first || second;\n    let mut bits = left | right;\n    bits |= 1;\n    let named = matches!(word, \"a\" | \"b\") || matches!(mode, Mode::A { .. } | Mode::B { .. });\n    command.spawn();\n}\n",
            &[(7, ".spawn()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let ran = ready || command.status().is_ok();\n    let done = first || second;\n    let bits = left | command.output().is_ok() as u8;\n}\n",
            &[(3, ".status()", true), (5, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let run = || {\n        command.spawn();\n    };\n    command.output();\n}\n",
            &[(4, ".spawn()", false), (6, ".output()", true)],
        ),
        (
            "fn case() {\n    let quiet = spawn_quiet();\n    let run = || { Command::new(\"true\") }.status();\n    drop(quiet);\n    run();\n}\n",
            &[(3, ".status()", false)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let run = move || -> Buf<{ 4 }> {\n        command.spawn();\n    };\n    command.output();\n}\n",
            &[(4, ".spawn()", false), (6, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let run = move || -> [u8; { 4 }] {\n        command.spawn();\n        [0; 4]\n    };\n    command.output();\n}\n",
            &[(4, ".spawn()", false), (7, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let one = || cast::<Vec<A>, B>(command.status());\n    let two = || cast::<fn() -> A, B>(command.status());\n    let three = || Ok::<Option<_>, std::io::Error>(Some(command.status()?));\n    let four = || <Command as Runs<A, B>>::status(&mut command);\n    command.output();\n}\n",
            &[
                (3, ".status()", false),
                (4, ".status()", false),
                (5, ".status()", false),
                (6, "status", false),
                (7, ".output()", true),
            ],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let f = || make() as Pair<A, B> == command.status();\n    command.output();\n}\n",
            &[(3, ".status()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let f = || x as <T as Tr<A, B>>::Out == command.status();\n    command.output();\n}\n",
            &[(3, ".status()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let f = || 1 << n;\n    command.output();\n    consume(|| 1 << n, command.status());\n    consume(|| a < b, c > command.spawn());\n}\n",
            &[
                (4, ".output()", true),
                (5, ".status()", true),
                (6, ".spawn()", true),
            ],
        ),
        (
            "fn case() {\n    let _quiet = spawn_quiet();\n    let f = || n < <Pair<A, B>>::LEN && command.status().is_ok();\n    command.output();\n}\n",
            &[(3, ".status()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    match || {0} { _ => drop(g) };\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    consume(|| num::<{1 << 2}>(), drop(g));\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    consume(|| 0 as u8 <= 1, drop(g));\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let f = || { let h = spawn_quiet(); drop(h); };\n    c.status();\n}\n",
            &[(4, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop(g,);\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop(g,);\n    let _f = || n < <Buf<{1 < 2}>>::LEN;\n    { let h = spawn_quiet(); }\n    let _ = 1 > 0;\n    c.status();\n}\n",
            &[(7, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || take::<{4 >> 1}, 2>(c.status());\n    drop(g);\n    f();\n}\n",
            &[(3, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || -> Buf<{4 >> 1}, {2}> { c.spawn(); Buf };\n    drop(g);\n    f();\n}\n",
            &[(3, ".spawn()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let _f = || num::<{1 << 2}>();\n    c.output();\n}\n",
            &[(4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let _f = || -> Buf<{1 << 2}> { Buf };\n    c.output();\n}\n",
            &[(4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let _f = || pick::<{ 1 < 2 }, B>();\n    c.output();\n}\n",
            &[(4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || p as *const Pair<u8, u8> == { c.status(); std::ptr::null() };\n    drop(g);\n    f();\n}\n",
            &[(3, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let f = || p as *const Pair<<T as Tr>::Out, u8> == { c.status(); std::ptr::null() };\n    c.output();\n}\n",
            &[(3, ".status()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || -> ty!{} { c.spawn(); };\n    c.output();\n    drop(g);\n    f();\n}\n",
            &[(3, ".spawn()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || -> ! { c.spawn(); loop {} };\n    c.output();\n}\n",
            &[(3, ".spawn()", false), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop::<_>(g);\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop::<_>(g,);\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop::<Buf<{4 >> 1}>>(g);\n    c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop::<_>(h);\n    c.status();\n}\n",
            &[(4, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let mut f = move || p as &Pair<u8, u8> == { c.status(); q };\n    drop(g);\n    f();\n}\n",
            &[(3, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    drop::<_>(h);\n    keep(g);\n    c.status();\n}\n",
            &[(5, ".status()", false)],
        ),
        (
            "fn prepare_after_angle(ready: bool) -> impl FnOnce() {\n    let _quiet = spawn_quiet();\n    let _f = || num::<{ 1 << 2 }>();\n    if ready {\n        std::hint::black_box(());\n    }\n    || {\n        let _ = std::process::Command::new(\"true\").status();\n    }\n}\n",
            &[(8, ".status()", false)],
        ),
        (
            "fn prepare(ready: bool) -> impl FnOnce() {\n    let _quiet = spawn_quiet();\n    if ready {\n        std::hint::black_box(());\n    }\n    || {\n        let _ = std::process::Command::new(\"true\").status();\n    }\n}\n",
            &[(7, ".status()", false)],
        ),
        (
            "fn case(ready: bool) {\n    let _quiet = spawn_quiet();\n    let both = if ready { a } else { b } || c.status().is_ok();\n    let either = match v { _ => a } || c.output().is_ok();\n}\n",
            &[(3, ".status()", true), (4, ".output()", true)],
        ),
        (
            "fn prepare(ready: bool) -> impl FnOnce() {\n    if ready {\n        std::hint::black_box(());\n    }\n    || {\n        let _quiet = spawn_quiet();\n        let _ = std::process::Command::new(\"true\").status();\n    }\n}\n",
            &[(7, ".status()", true)],
        ),
        (
            "fn make(ready: bool) -> impl FnOnce(u8) -> u8 {\n    let _quiet = spawn_quiet();\n    if ready {\n        std::hint::black_box(());\n    }\n    |n| {\n        c.status();\n        n\n    }\n}\n",
            &[(7, ".status()", false)],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if x { y } else if z { y } else { y }\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    match v { _ => {} }\n    || c.status()\n}\nfn c() -> impl FnOnce() {\n    let g = spawn_quiet();\n    while x { y }\n    || c.status()\n}\nfn d() -> impl FnOnce() {\n    let g = spawn_quiet();\n    for x in y { z }\n    || c.status()\n}\nfn e() -> impl FnOnce() {\n    let g = spawn_quiet();\n    'out: loop { break 'out; }\n    || c.status()\n}\nfn f() -> impl FnOnce() {\n    let g = spawn_quiet();\n    unsafe { y() }\n    || c.status()\n}\nfn g() -> impl FnOnce() {\n    let g = spawn_quiet();\n    { y() }\n    || c.status()\n}\nfn h() -> impl FnOnce() {\n    let g = spawn_quiet();\n    fn inner() {}\n    || c.status()\n}\n",
            &[
                (4, ".status()", false),
                (9, ".status()", false),
                (14, ".status()", false),
                (19, ".status()", false),
                (24, ".status()", false),
                (29, ".status()", false),
                (34, ".status()", false),
                (39, ".status()", false),
            ],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    impl Local { fn foo() {} }\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    mod inner { fn foo() {} }\n    || c.status()\n}\nfn c() -> impl FnOnce() {\n    let g = spawn_quiet();\n    struct S { a: u8 }\n    || c.status()\n}\nfn d() -> impl FnOnce() {\n    let g = spawn_quiet();\n    enum E { A, B }\n    || c.status()\n}\nfn e() -> impl FnOnce() {\n    let g = spawn_quiet();\n    union U { a: u8 }\n    || c.status()\n}\nfn f() -> impl FnOnce() {\n    let g = spawn_quiet();\n    trait T { fn foo(); }\n    || c.status()\n}\nfn g() -> impl FnOnce() {\n    let g = spawn_quiet();\n    extern \"C\" { fn ext(); }\n    || c.status()\n}\nfn h() -> impl FnOnce() {\n    let g = spawn_quiet();\n    pub fn inner() {}\n    || c.status()\n}\nfn i() -> impl FnOnce() {\n    let g = spawn_quiet();\n    async { y() }\n    || c.status()\n}\nfn j() -> impl FnOnce() {\n    let g = spawn_quiet();\n    const fn inner() {}\n    || c.status()\n}\nfn k() -> impl FnOnce() {\n    let g = spawn_quiet();\n    #[inline] fn inner() {}\n    || c.status()\n}\n",
            &[
                (4, ".status()", false),
                (9, ".status()", false),
                (14, ".status()", false),
                (19, ".status()", false),
                (24, ".status()", false),
                (29, ".status()", false),
                (33, "ext", false),
                (34, ".status()", false),
                (39, ".status()", false),
                (44, ".status()", true),
                (49, ".status()", false),
                (54, ".status()", false),
            ],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let g = spawn_quiet();\n    let s = S { a: 1 };\n    || c.status()\n}\nfn case(m: Mode) {\n    let g = spawn_quiet();\n    match m {\n        Mode::A { .. } | Mode::B { .. } | Mode::C => c.output(),\n    };\n}\n",
            &[(4, ".status()", false), (9, ".output()", true)],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    for x in [0; 4] { z }\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    fn inner(_: [u8; 4]) {}\n    || c.status()\n}\n",
            &[(4, ".status()", false), (9, ".status()", false)],
        ),
        (
            "fn make(v: &[Step]) -> impl FnOnce() {\n    let g = spawn_quiet();\n    if v.iter().any(|x| { x.ok() }) { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case(ready: bool) {\n    let g = spawn_quiet();\n    let n = [0; 4].len() | usize::from(c.status().is_ok());\n    let both = check(if ready { a } else { b } || c.output().is_ok());\n}\n",
            &[(3, ".status()", true), (4, ".output()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    #[allow(unused)]\n    let ok = matches!(m, Mode::A { .. } | Mode::B);\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(5, ".status()", false)],
        ),
        (
            "const OK: bool = matches!(MODE, Mode::A { .. } | Mode::B);\nfn case() {\n    let g = spawn_quiet();\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    #[allow(unused)]\n    let mask = Flags { bits: 1 } | other;\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(5, ".status()", false)],
        ),
        (
            "const MASK: Flags = Flags { bits: 1 } | OTHER;\nfn case() {\n    let g = spawn_quiet();\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "pub(crate) static MASK: Flags = Flags { bits: 1 } | OTHER;\nfn case() {\n    let g = spawn_quiet();\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    union |= Flags { bits: 1 } | other;\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    #[cfg(test)] #[inline] fn inner() {}\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    pub(crate) fn inner() {}\n    || c.status()\n}\nfn c() -> impl FnOnce() {\n    let g = spawn_quiet();\n    const unsafe fn inner() {}\n    || c.status()\n}\n",
            &[
                (4, ".status()", false),
                (9, ".status()", false),
                (14, ".status()", false),
            ],
        ),
        (
            "fn case(a: bool) {\n    let g = spawn_quiet();\n    #[allow(unused)]\n    let n = if a { 1 } else { 2 } | b | usize::from(c.status().is_ok());\n}\n",
            &[(4, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    if matches!(m, Mode::A { .. } | Mode::B) { y }\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "struct S([u8; { A } | B]);\nfn case() {\n    let g = spawn_quiet();\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case(m: Mode) {\n    let g = spawn_quiet();\n    match m {\n        Mode::Cycle { .. } if ready => a,\n        Mode::Closed | Mode::Cycle { .. } | Mode::Open { .. } => b,\n    }\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(7, ".status()", false)],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    fn inner<const N: usize = 4>() {}\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if n >= 4 { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false), (9, ".status()", false)],
        ),
        (
            "fn make(v: &[Mode]) -> impl FnOnce() {\n    let g = spawn_quiet();\n    if v.iter().any(|m| match m { Mode::A => true, _ => false }) { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn a() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if let Pair { field: true } = p { let y = 1; }\n    || c.status()\n}\nfn b() -> impl FnOnce() {\n    let g = spawn_quiet();\n    while let Pair { a, .. } = it.next() { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false), (9, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if unsafe { f() } == 3 { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let g = spawn_quiet();\n    for x in take::<{ 4 }>() { z }\n    || c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if match m { Mode::A => true, _ => false } && ready { y }\n    || c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce() {\n    let g = spawn_quiet();\n    if let Pair { field: true } = p { y }\n    || {\n        let quiet = spawn_quiet();\n        c.status();\n    }\n}\n",
            &[(6, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let n = if unsafe { f() } == 3 { 1 } else { 2 } | usize::from(c.status().is_ok());\n}\n",
            &[(3, ".status()", true)],
        ),
        (
            "fn a() {\n    let g = spawn_quiet();\n    if ready { y }\n    let n = if c { 1 } else { 2 } | mask;\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\nfn b() {\n    let g = spawn_quiet();\n    if ready { y }\n    let ok = if c { d } else { e } || late;\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(5, ".status()", false), (13, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce(u8, u8) {\n    let g = spawn_quiet();\n    if let Pair { field: true } = p { y }\n    |a: u8, b: u8| c.status()\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn a() -> impl FnOnce(Vec<u8>) {\n    let g = spawn_quiet();\n    if x { y } else { z }\n    |v: Vec<u8>| c.status()\n}\nfn b() {\n    let g = spawn_quiet();\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(4, ".status()", false), (8, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    const MASK: u8 = Flags { bits: 1 } | low | c.status().code();\n    union |= Flags { bits: 1 } | low | c.output().len();\n    pub(crate) static WIDE: u8 = Flags { bits: 1 } | low | c.spawn().id();\n}\n",
            &[
                (3, ".status()", true),
                (4, ".output()", true),
                (5, ".spawn()", true),
            ],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    if check(Flags { bits: 1 } | low | c.status().is_ok()) { y }\n    let v = [0; { WIDE } | low | c.output().len()];\n}\n",
            &[(3, ".status()", true), (4, ".output()", true)],
        ),
        (
            "fn case(m: Mode) {\n    let g = spawn_quiet();\n    match m {\n        Mode::Cycle { .. } if ready => a,\n        Mode::Closed | Mode::Cycle { .. } | Mode::Open { .. } | Mode::Wide => c.status(),\n    };\n}\n",
            &[(5, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    let ok = ready || low | c.status().code();\n}\n",
            &[(3, ".status()", true)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    if ready { y }\n    let n = if c { 1 } else { 2 } | keep(|a: u8, b: u8| c.status());\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce([u8; 3], u8) {\n    let g = spawn_quiet();\n    |_: [u8; { 1 | 2 }], _: u8| c.status()\n}\n",
            &[(3, ".status()", false)],
        ),
        (
            "fn make() -> impl FnOnce(u8) {\n    let g = spawn_quiet();\n    if ready { y }\n    |x: u8| keep(|a: u8, b: u8| c.status())\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    if ready { y }\n    || late;\n    let run = |a: u8, b: u8| c.status();\n    drop(g);\n    run(1, 2);\n}\n",
            &[(5, ".status()", false)],
        ),
        (
            "fn case() {\n    let g = spawn_quiet();\n    if ready { y }\n    let n = if c { 1 } else { 2 } | |a: u8, b: u8| c.status();\n}\n",
            &[(4, ".status()", false)],
        ),
        (
            "fn case(m: Mode) {\n    let g = spawn_quiet();\n    match m {\n        | Mode::A => c.status(),\n    };\n}\n",
            &[(4, ".status()", true)],
        ),
        (
            "#![doc = link_name!()]\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n",
            &[(4, ".status()", true)],
        ),
        (
            "#![doc = link_name!()]\nhead_form! {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
            &[(5, ".status()", true)],
        ),
        (
            "#![cfg_attr(any(), path = \"starts.inc\")]\nhead_form! {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
            &[(1, "path", false), (5, ".status()", true)],
        ),
        (
            "#![doc = link_name!()]\nhead_form! {\n#![allow(unused)]\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
            &[
                (2, "head_form! with an inner attribute", false),
                (5, "spawn_quiet", false),
                (6, ".status()", false),
            ],
        ),
        (
            "#![doc = link_name!()]\nhead_form! name {\nfn case() {\n    let g = spawn_quiet();\n    c.status();\n}\n}\n",
            &[
                (2, "head_form! with a name", false),
                (4, "spawn_quiet", false),
                (5, ".status()", false),
            ],
        ),
        (
            "#![doc = r#\"\n#[test]\nfn unguarded() {\n    let _ = std::process::Command::new(\"true\").status();\n}\n// \"#]\n",
            none,
        ),
    ];

    let mut failed = Vec::new();
    for (row, (text, expected)) in planted.into_iter().enumerate() {
        let read = starts(text).map(|read| {
            let read = read.into_iter();
            read.map(|start| (start.line, start.token, start.credit.is_some()))
        });
        let expected = expected
            .iter()
            .map(|(line, token, guarded)| (*line, token.to_string(), *guarded));
        differ(
            &mut failed,
            format!("moved row {}", row + 1),
            read,
            expected.collect(),
        );
    }
    for (row, (text, expected)) in KINDS.into_iter().enumerate() {
        let row = row + 1;
        let bare = starts(text);
        let read = bare.as_ref().map_err(String::clone);
        let read = read.map(|read| listed(read).into_iter());
        let expected = expected.split_terminator(", ").map(str::to_owned);
        differ(
            &mut failed,
            format!("kind row {row}"),
            read,
            expected.collect(),
        );
        let whole = text.trim_start_matches('\u{feff}');
        let wrapped = starts(&format!("head_form! {{\n{whole}}}\n"));
        let inner = parsed(whole).is_ok_and(|(_, file)| !file.attrs.is_empty());
        let report = "1  head_form! with an inner attribute None";
        let (kept, expected) = match bare.as_deref() {
            Ok(_) if inner => (1, vec![report.to_owned()]),
            Ok(bare) => (usize::MAX, placed(bare, 1)),
            Err(_) => (usize::MAX, Vec::new()),
        };
        let wrapped = wrapped.map(|read| placed(&read, 0).into_iter().take(kept));
        differ(
            &mut failed,
            format!("kind row {row} in a wrapper"),
            wrapped,
            expected,
        );
    }
    let (text, expected) = FUNCTIONS;
    let read = starts(text).map(|read| read.into_iter().map(|start| (start.line, start.function)));
    let expected = expected
        .iter()
        .map(|(line, name)| (*line, name.to_string()));
    differ(&mut failed, "functions".into(), read, expected.collect());
    for (row, (text, expected)) in REFUSED.into_iter().enumerate() {
        let read = starts(text);
        if !matches!(&read, Err(error) if error.starts_with(expected)) {
            failed.push(format!(
                "refused row {}: read {read:?}, expected {expected}",
                row + 1
            ));
        }
    }
    failed.extend(planted_trees());
    assert_eq!(failed, Vec::<String>::new());
}

fn placed(read: &[Start], by: usize) -> Vec<String> {
    let placed = read.iter().map(|start| {
        let credit = start.credit.as_ref().map(|credit| credit.to_string());
        let line = start.line + by;
        format!("{line} {} {} {credit:?}", start.function, start.token)
    });
    placed.collect()
}

fn listed(read: &[Start]) -> Vec<String> {
    let listed = read.iter().map(|start| {
        let guard = start.credit.as_ref().map(|credit| format!("|{credit}"));
        let (line, token) = (start.line, &start.token);
        format!("{line}|{token}{}", guard.unwrap_or_default())
    });
    listed.collect()
}

#[test]
fn the_start_scan_credits_a_start_function_s_starts_to_its_guard_parameter_in_a_binding_form_alone()
{
    let rows = |rows: &str| -> Vec<String> {
        let rows = rows.split_terminator(", ").map(str::to_owned);
        rows.collect()
    };
    let read = |read: Result<Vec<Start>, String>| read.map(|read| listed(&read).into_iter());
    let (form, other) = START_READS;
    let mut failed = Vec::new();
    let row = "the baseline as a binding form".to_owned();
    differ(&mut failed, row, read(form_starts(START_FORM)), rows(form));
    let row = "the baseline as another source".to_owned();
    differ(&mut failed, row, read(starts(START_FORM)), rows(other));
    for (row, (held, planted, expected)) in START_PLANTS.into_iter().enumerate() {
        let row = format!("start plant {}", row + 1);
        let text = START_FORM.replacen(held, planted, 1);
        if text == START_FORM {
            failed.push(format!("{row}: the baseline holds no {held:?}"));
        }
        differ(&mut failed, row, read(form_starts(&text)), rows(expected));
    }
    assert_eq!(failed, Vec::<String>::new());
}

fn differ<T: PartialEq + std::fmt::Debug>(
    failed: &mut Vec<String>,
    row: String,
    read: Result<impl Iterator<Item = T>, String>,
    expected: Vec<T>,
) {
    let read = read.map(Vec::from_iter);
    if read.as_ref() != Ok(&expected) {
        failed.push(format!("{row}: read {read:?}, expected {expected:?}"));
    }
}

fn thread_cpu_time() -> std::time::Duration {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid, writable `timespec` that outlives the call, and `clock_gettime` writes
    // only that struct.
    let failed = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut now) };
    assert_eq!(failed, 0, "the thread's CPU clock reads");
    std::time::Duration::new(
        u64::try_from(now.tv_sec).expect("whole seconds from zero"),
        u32::try_from(now.tv_nsec).expect("nanoseconds below a second"),
    )
}

/// A drop or an ungated shadowing `let` removes the matching guard record. A gated shadow keeps one record for
/// the name. For each input, the scanner must report exactly one cell start within `BOUND` of scanning-thread
/// CPU time.
#[test]
fn blocks_of_many_guard_records_read_within_their_bound() {
    const LINES: usize = 20_000;
    const HELD: usize = 4_000;
    const BOUND: std::time::Duration = std::time::Duration::from_secs(20);
    let run = "    crate::exact_child::run(id, deadline, body);\n}\n";
    let repeated = |line: &str| format!("fn f() {{\n{}{run}", line.repeat(LINES));
    let guards: String = (0..HELD)
        .map(|at| format!("        let g{at} = spawn_quiet();\n"))
        .collect();
    let tail = format!("        [{}]\n", "w, ".repeat(LINES));
    let held = format!("fn f() {{\n    let kept = {{\n{guards}{tail}    }};\n{run}");
    let gated = repeated("    #[cfg(any())] let g = spawn_quiet();\n");
    let dropped = repeated("    let g = spawn_quiet(); drop(g);\n");
    let shadowed = repeated("    let g = spawn_quiet(); let g = 1;\n");
    let texts = [
        ("gated shadows", gated, LINES + 2, false),
        ("dropped guards", dropped, LINES + 2, true),
        ("shadowed guards", shadowed, LINES + 2, false),
        ("a long tail", held, HELD + 5, true),
    ];
    let mut failed = Vec::new();
    for (shape, text, line, credited) in texts {
        let begun = thread_cpu_time();
        let read = starts(&text).map(|read| {
            let read = read.into_iter();
            read.map(|start| (start.line, start.token, start.credit.is_some()))
                .collect::<Vec<_>>()
        });
        let took = thread_cpu_time().checked_sub(begun);
        let bounded = took.is_some_and(|took| took <= BOUND);
        if !bounded || read != Ok(vec![(line, "run".to_owned(), credited)]) {
            failed.push(format!("{shape}: read {read:?} in {took:?} of CPU time"));
        }
    }
    assert_eq!(failed, Vec::<String>::new());
}
