use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use crate::classes::compiled;
use crate::control_text::module_scopes;
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::selector::command::load_declared;
use crate::selector::other_crate_tests::{WORD_CHECK, checkout_with_tools_lists};
use crate::selector::{judge_ordinary, parse_listing, serve};
use crate::text::Text;
use crate::verify_receipts::{self, Arch, LaneRoot, LibtestRoot, no_scope, unweighed};

use super::check::{at, names as listed_names};

const ARCHES: [&str; 2] = ["x86_64", "aarch64"];

fn arch_of(name: &str) -> Arch {
    let found = Arch::LANE.into_iter().find(|arch| arch.name() == name);
    found.expect("a lane architecture")
}

#[derive(Debug, PartialEq, Eq)]
enum Fault {
    Value(String),
    Lookup(String),
    Read(String),
}

fn told<T>(read: Result<T, verify_receipts::Fault>) -> Result<T, Fault> {
    read.map_err(|fault| {
        let reason = fault.reason().to_string();
        if unweighed(&fault) {
            Fault::Value(reason)
        } else if no_scope(&fault) {
            Fault::Lookup(reason)
        } else {
            Fault::Read(reason)
        }
    })
}

fn borrowed(names: &[String]) -> Vec<&str> {
    names.iter().map(String::as_str).collect()
}

fn listed(lane: &LaneRoot<'_>, required: &Value, arch: &str) -> Result<Vec<String>, Fault> {
    let lists = [&["tests"][..], &["modules"], &["unbuilt", arch]];
    let [tests, modules, unbuilt] = lists.map(|path| listed_names(required, path));
    told(lane.lane_listing(
        &borrowed(&tests),
        &borrowed(&modules),
        &borrowed(&unbuilt),
        arch_of(arch),
    ))
}

fn ignores(lane: &LaneRoot<'_>, ignored: &[String], arch: &str) -> Result<Vec<String>, Fault> {
    told(lane.lane_ignores(&borrowed(ignored), arch_of(arch)))
}

fn lane_compiles(
    root: &str,
    directory: &Path,
    test: &str,
    arch: &str,
    module: bool,
) -> Result<bool, Fault> {
    let source = directory.join("lib.rs");
    let lane = LaneRoot::new(root, directory, &source);
    told(lane.lane_compiles(test, arch_of(arch), module))
}

fn lane_witness(
    root: &str,
    directory: &Path,
    module: &str,
    arch: &str,
) -> Result<Option<String>, Fault> {
    let source = directory.join("lib.rs");
    let lane = LaneRoot::new(root, directory, &source);
    told(lane.lane_witness(module, arch_of(arch)))
}

fn lane_listing(
    root: &str,
    directory: &Path,
    required: &Value,
    arch: &str,
) -> Result<Vec<String>, Fault> {
    let source = directory.join("lib.rs");
    listed(&LaneRoot::new(root, directory, &source), required, arch)
}

fn lane_ignores(
    root: &str,
    directory: &Path,
    ignored: &[String],
    arch: &str,
) -> Result<Vec<String>, Fault> {
    let source = directory.join("lib.rs");
    ignores(&LaneRoot::new(root, directory, &source), ignored, arch)
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Root {
    krate: String,
    target: String,
    root: LibtestRoot,
    header: String,
}

fn libtest_roots(declared: &Value) -> Vec<Root> {
    let rooted = verify_receipts::libtest_roots(&top(), declared);
    let rooted = rooted.expect("the listing reader roots each target");
    let headed = |(krate, target, root): (String, String, LibtestRoot)| {
        let (all, _) = root.listings(&[], &[]);
        let header = all.lines().next().expect("a listing opens with its header");
        let header = header.to_owned();
        Root {
            krate,
            target,
            root,
            header,
        }
    };
    rooted.into_iter().map(headed).collect()
}

fn listing(names: &[String], header: &str) -> String {
    let mut text = format!("{header}\n");
    text.extend(names.iter().map(|name| format!("{name}: test\n")));
    let plural = if names.len() == 1 { "" } else { "s" };
    text.push_str(&format!("\n{} test{plural}, 0 benchmarks\n", names.len()));
    text
}

fn judged(
    scratch: &Scratch,
    root: &Root,
    names: &[String],
    ignored: &[String],
    arch: Option<&str>,
) -> (u8, Value) {
    let (list, ignores) = (scratch.0.join("list.txt"), scratch.0.join("ignored.txt"));
    let all: Vec<String> = names.iter().chain(ignored).cloned().collect();
    fs::write(&list, listing(&all, &root.header)).expect("the listing is written");
    fs::write(&ignores, listing(ignored, &root.header)).expect("the listing is written");
    let mut args: Vec<OsString> = [
        "listing",
        "--cfg",
        "ordinary",
        "--crate",
        &root.krate,
        "--target",
        &root.target,
    ]
    .map(OsString::from)
    .to_vec();
    if let Some(arch) = arch {
        args.extend([OsString::from("--arch"), OsString::from(arch)]);
    }
    args.extend([
        OsString::from("--list"),
        list.into_os_string(),
        OsString::from("--ignored"),
        ignores.into_os_string(),
    ]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = serve(&top(), &args, &mut out, &mut err);
    let report = crate::json::parse(String::from_utf8(out).expect("UTF-8").trim_end())
        .expect("the report is JSON");
    (code, report)
}

fn reason(report: &Value) -> String {
    match at(report, &["reason"]) {
        Some(Value::String(reason)) => reason.to_string(),
        _ => String::new(),
    }
}

#[test]
fn each_lane_architecture_lists_every_required_control() {
    let (declared, _) = load_declared(&top()).expect("the checkout's inventory loads");
    let scratch = Scratch::new("selector-lane-build");
    for arch in ARCHES {
        for root in libtest_roots(&declared) {
            let entry = at(&declared, &["ordinary", &root.krate]).expect("the crate");
            let required = at(entry, &["required", &root.target]).expect("the witnesses");
            let ignored = listed_names(entry, &["ignored", &root.target]);
            let lane = root.root.lane();
            let names = listed(&lane, required, arch).expect("the listing reads");
            let ignores = ignores(&lane, &ignored, arch).expect("the ignores read");
            let (code, report) = judged(&scratch, &root, &names, &ignores, Some(arch));
            assert_eq!(
                code,
                0,
                "a listing of {} on {arch}: {}",
                root.target,
                reason(&report)
            );
            let controls = listed_names(required, &["tests"]);
            let unbuilt = listed_names(required, &["unbuilt", arch]);
            let active: Vec<&String> = controls
                .iter()
                .filter(|control| {
                    !unbuilt
                        .iter()
                        .any(|module| control.starts_with(&format!("{module}::")))
                })
                .collect();
            for control in &active {
                assert!(
                    names.contains(control),
                    "a listing of {} on {arch} omits the required control {control}",
                    root.target
                );
            }
            if let Some(control) = active.first() {
                let renamed: Vec<String> = names
                    .iter()
                    .map(|name| {
                        if name == *control {
                            format!("{name}_renamed")
                        } else {
                            name.clone()
                        }
                    })
                    .collect();
                let (code, report) = judged(&scratch, &root, &renamed, &ignores, Some(arch));
                let wanted = format!("{} omits required controls ['{control}']", root.target);
                assert_eq!((code, reason(&report)), (1, wanted));
            }
            if at(required, &["unbuilt", arch]).is_none() {
                let (code, report) = judged(&scratch, &root, &names, &ignores, None);
                assert_eq!(
                    code,
                    0,
                    "a lane's listing of {} on {arch}: {}",
                    root.target,
                    reason(&report)
                );
            }
        }
    }
}

#[test]
fn a_control_listed_under_the_other_tools_target_is_missing_from_its_own() {
    let (declared, _) = checkout_with_tools_lists();
    let roots: Vec<Root> = libtest_roots(&declared)
        .into_iter()
        .filter(|root| root.krate == "kestrike-tools")
        .collect();
    let entry = at(&declared, &["ordinary", "kestrike-tools"]).expect("the crate");
    let tools = [Text::from("kestrike-tools")];
    let targets: Vec<Text> = roots
        .iter()
        .map(|root| Text::from(root.target.as_str()))
        .collect();
    for arch in ARCHES {
        let mut sections = Vec::new();
        for root in &roots {
            let required = at(entry, &["required", &root.target]).expect("the witnesses");
            let ignored = listed_names(entry, &["ignored", &root.target]);
            let lane = root.root.lane();
            let names = listed(&lane, required, arch).expect("the listing reads");
            let ignores = ignores(&lane, &ignored, arch).expect("the ignores read");
            sections.push((root, names, ignores));
        }
        let judged = |sections: &[(&Root, Vec<String>, Vec<String>)]| {
            let (mut all, mut ignored) = (String::new(), String::new());
            for (root, names, ignores) in sections {
                let listed: Vec<String> = names.iter().chain(ignores).cloned().collect();
                all.push_str(&listing(&listed, &root.header));
                ignored.push_str(&listing(ignores, &root.header));
            }
            let list = parse_listing(&Text::from(all), "--list").expect("the listing parses");
            let ignored = parse_listing(&Text::from(ignored), "--ignored").expect("it parses");
            judge_ordinary(
                &declared,
                &tools,
                &targets,
                &list,
                &ignored,
                None,
                Some(arch),
            )
            .map(|_| ())
            .map_err(|reported| reported.error.to_string())
        };
        assert_eq!(judged(&sections), Ok(()), "{arch}");
        let [library, cases] = &mut sections[..] else {
            panic!("the tools crate requires tests of two targets");
        };
        assert_eq!(
            (&*library.0.target, &*cases.0.target),
            ("kestrike_tools", "tools")
        );
        let before = cases.1.len();
        cases.1.retain(|name| name != WORD_CHECK);
        assert_eq!(cases.1.len() + 1, before, "{arch}");
        assert!(
            cases
                .1
                .iter()
                .any(|name| name.starts_with("readiness_words::"))
        );
        library.1.push(WORD_CHECK.to_owned());
        let wanted = format!("tools omits required controls ['{WORD_CHECK}']");
        assert_eq!(judged(&sections), Err(wanted), "{arch}");
    }
}

/// A module declared twice, by a file that reads and by a file that holds bytes outside UTF-8:
/// the reader fails with the second file's path and gives no answer from the first alone.
#[test]
#[should_panic(expected = "unread.rs")]
fn a_module_file_that_does_not_decode_fails_the_reader_and_is_no_absent_candidate() {
    let scratch = Scratch::new("selector-lane-unread");
    let root = "#[path = \"read.rs\"]\nmod twin;\n#[path = \"unread.rs\"]\nmod twin;\n";
    write_all(&scratch, &[("read.rs", "#[test]\nfn held() {}\n")]);
    fs::write(scratch.0.join("unread.rs"), [0xff, 0xfe]).expect("the file is written");
    read(root, &scratch.0, "twin::held");
}

#[test]
#[should_panic(expected = "declared with no file at")]
fn a_module_file_that_links_to_itself_is_a_fault_beside_a_declaration_that_reads() {
    let scratch = Scratch::new("selector-lane-looped");
    let root = "#[path = \"read.rs\"]\nmod twin;\n#[path = \"looped.rs\"]\nmod twin;\n";
    write_all(&scratch, &[("read.rs", "#[test]\nfn held() {}\n")]);
    let link = scratch.0.join("looped.rs");
    std::os::unix::fs::symlink("looped.rs", link).expect("the link is made");
    read(root, &scratch.0, "twin::held");
}

#[test]
fn a_flat_module_file_that_links_to_itself_is_no_file_and_the_nested_file_answers() {
    let scratch = Scratch::new("selector-lane-flat");
    write_all(&scratch, &[("flat/mod.rs", "#[test]\nfn held() {}\n")]);
    let link = scratch.0.join("flat.rs");
    std::os::unix::fs::symlink("flat.rs", link).expect("the link is made");
    let compiled = on_both("mod flat;\n", &scratch.0, "flat::held", false);
    assert_eq!(compiled, (true, true));
}

#[test]
#[should_panic(expected = "line 2: a carriage return with no line feed behind it")]
fn a_module_file_with_a_lone_carriage_return_fails_the_reader() {
    let scratch = Scratch::new("selector-lane-returned");
    let text = "fn helper() {}\r\n// a note\r#[test]\nfn held() {}\n";
    write_all(&scratch, &[("returned.rs", text)]);
    read("mod returned;\n", &scratch.0, "returned::held");
}

fn read(root: &str, directory: &Path, test: &str) {
    if let Err(Fault::Read(reason)) = lane_compiles(root, directory, test, "x86_64", false) {
        panic!("{reason}");
    }
}

fn write_all(scratch: &Scratch, files: &[(&str, &str)]) {
    for (name, text) in files {
        let path = scratch.0.join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("the directory is made");
        fs::write(path, text).expect("the file is written");
    }
}

fn on_both(root: &str, directory: &Path, test: &str, module: bool) -> (bool, bool) {
    let at = |arch| {
        lane_compiles(root, directory, test, arch, module)
            .unwrap_or_else(|fault| panic!("{test}: {fault:?}"))
    };
    (at("x86_64"), at("aarch64"))
}

const CFG_ROOT: &str = concat!(
    "#[cfg(all(test, target_os = \"linux\", any(miri, not(target_arch = \"aarch64\"))))]\nmod scripted;\n",
    "mod inner;\n",
    "#[cfg(all(test, target_arch = \"x86_64\"))]\nmod twice;\n#[cfg(all(test, target_arch = \"aarch64\"))]\nmod twice;\n",
    "mod ghost;\n#[path = \"scripted.rs\"]\nmod split;\n#[path = \"inner.rs\"]\nmod split;\n",
    "#[cfg(test)]\nmod tests {\n",
    "    #[cfg(target_arch = \"aarch64\")]\n    #[test]\n    fn gated() {}\n",
    "    #[test]\n    fn free() {}\n",
    "    #[cfg(target_arch = \"aarch64\")]\n    #[cfg(test)]\n    #[test]\n    fn gated_first() {}\n",
    "    mod deeper {\n        #![cfg(target_arch = \"x86_64\")]\n\n        #[test]\n        fn held() {}\n    }\n",
    "    #[cfg_attr(target_arch = \"aarch64\", ignore = \"x\")]\n    #[test]\n    fn ignored_on_one() {}\n",
    "    #[cfg(feature = \"wide\")]\n    #[test]\n    fn featured() {}\n",
    "    #[cfg_attr(test, cfg(any()))]\n    #[test]\n    fn wrapped() {}\n",
    "    #[cfg_attr(test, allow(dead_code))]\n    #[test]\n    fn allowed() {}\n",
    "    #[cfg(test)]\n    fn helper() {}\n",
    "}\n",
);

#[test]
fn a_cfg_on_the_way_to_a_control_keeps_it_from_the_architecture_it_excludes() {
    let scratch = Scratch::new("selector-lane-cfg");
    write_all(
        &scratch,
        &[
            ("scripted.rs", "#[test]\nfn held() {}\n"),
            (
                "inner.rs",
                "#![cfg(not(target_arch = \"x86_64\"))]\n\n#[test]\nfn held() {}\n",
            ),
            ("twice.rs", "#[test]\nfn held() {}\n"),
        ],
    );
    let directory = &scratch.0;
    for (test, expected) in [
        ("scripted::held", (true, false)),
        ("inner::held", (false, true)),
        ("twice::held", (true, true)),
        ("tests::gated", (false, true)),
        ("tests::free", (true, true)),
        ("tests::deeper::held", (true, false)),
        ("tests::gated_first", (false, true)),
        ("tests::allowed", (true, true)),
        ("tests::helper", (false, false)),
    ] {
        assert_eq!(
            on_both(CFG_ROOT, directory, test, false),
            expected,
            "{test}"
        );
    }
    for (module, expected) in [
        ("scripted", (true, false)),
        ("inner", (false, true)),
        ("tests::deeper", (true, false)),
        ("tests", (true, true)),
    ] {
        assert_eq!(
            on_both(CFG_ROOT, directory, module, true),
            expected,
            "{module}"
        );
    }
    let gated = format!("#![cfg(target_arch = \"aarch64\")]\n{CFG_ROOT}");
    assert_eq!(
        on_both(&gated, directory, "tests::free", false),
        (false, true)
    );
    for (test, fault) in [
        (
            "tests::ignored_on_one",
            Fault::Value("an attribute that is no cfg names target_arch".into()),
        ),
        (
            "tests::featured",
            Fault::Value(
                "names feature, which the workspace lane's build declares no value for".into(),
            ),
        ),
        (
            "tests::wrapped",
            Fault::Value("an attribute that is no cfg applies one".into()),
        ),
        (
            "tests::absent",
            Fault::Lookup("tests declares no fn absent".into()),
        ),
        (
            "absent::held",
            Fault::Lookup("the crate root declares no mod absent".into()),
        ),
        (
            "ghost::held",
            Fault::Read("a module on the way to the test is declared with no file at ".into()),
        ),
        (
            "split::held",
            Fault::Lookup("the module path 'split' resolves to 2 module scopes".into()),
        ),
    ] {
        let found = lane_compiles(CFG_ROOT, directory, test, "aarch64", false).expect_err(test);
        match (&found, &fault) {
            (Fault::Value(found), Fault::Value(words))
            | (Fault::Lookup(found), Fault::Lookup(words))
            | (Fault::Read(found), Fault::Read(words)) => {
                assert!(found.contains(words.as_str()), "{test}: {found}");
            }
            _ => panic!("{test}: {found:?} is not {fault:?}"),
        }
    }
}

const WITNESS_ROOT: &str = concat!(
    "mod outer;\n",
    "#[cfg(test)]\nmod hollow {\n",
    "    #[cfg(target_arch = \"x86_64\")]\n    #[test]\n    fn only_x86() {}\n",
    "    fn helper() {}\n",
    "}\n",
    "#[cfg(test)]\nmod mixed {\n",
    "    #[cfg(feature = \"wide\")]\n    #[test]\n    fn featured() {}\n",
    "    #[test]\n    fn plain() {}\n",
    "}\n",
    "mod bare {\n    fn helper() {}\n    mod deeper {\n        fn helper() {}\n    }\n}\n",
    "#[cfg(not(target_arch = \"aarch64\"))]\nmod gone {\n    #[test]\n    fn held() {}\n}\n",
    "mod ghost;\n",
    "mod above {\n    mod ghost;\n    mod below {\n        #[test]\n        fn held() {}\n    }\n}\n",
    "mod spare {\n    #[cfg(any())]\n    #[test]\n    fn never() {}\n    #[cfg(any())]\n    mod never {}\n",
    "    #[test]\n    fn compiled() {}\n}\n",
    "mod void {\n    #[cfg(any())]\n    mod never {\n        #[test]\n        fn held() {}\n    }\n}\n",
    "mod included {\n    include!(\"cases.rs\");\n}\n",
);

fn required(modules: &[&str], tests: &[&str], unbuilt: &[&str]) -> Value {
    let list = |names: &[&str]| {
        Value::Array(
            names
                .iter()
                .map(|name| Value::String(Text::from(*name)))
                .collect(),
        )
    };
    let mut object = crate::json::Object::new();
    object.insert("modules", list(modules));
    object.insert("tests", list(tests));
    if !unbuilt.is_empty() {
        let mut by_arch = crate::json::Object::new();
        by_arch.insert("aarch64", list(unbuilt));
        object.insert("unbuilt", Value::Object(by_arch));
    }
    Value::Object(object)
}

#[test]
fn a_required_module_is_listed_by_a_test_its_sources_compile_on_the_architecture() {
    let scratch = Scratch::new("selector-lane-witness");
    write_all(
        &scratch,
        &[
            (
                "outer.rs",
                concat!(
                    "#[cfg(target_arch = \"x86_64\")]\n#[test]\nfn only_x86() {}\n\nfn helper() {}\n",
                    "mod nested {\n    #[cfg(target_arch = \"aarch64\")]\n    #[test]\n    fn only_aarch64() {}\n}\n",
                ),
            ),
            ("cases.rs", "#[test]\nfn compiled() {}\n"),
        ],
    );
    let directory = &scratch.0;
    let witness = |module, arch| lane_witness(WITNESS_ROOT, directory, module, arch);
    for (module, expected) in [
        ("hollow", (Some("hollow::only_x86"), None)),
        (
            "outer",
            (Some("outer::only_x86"), Some("outer::nested::only_aarch64")),
        ),
        ("outer::nested", (None, Some("outer::nested::only_aarch64"))),
        ("mixed", (Some("mixed::plain"), Some("mixed::plain"))),
        ("bare", (None, None)),
        ("gone", (Some("gone::held"), None)),
        ("spare", (Some("spare::compiled"), Some("spare::compiled"))),
        ("void", (None, None)),
        ("included", (None, None)),
    ] {
        let found = (witness(module, "x86_64"), witness(module, "aarch64"));
        let wanted = (expected.0.map(str::to_owned), expected.1.map(str::to_owned));
        assert_eq!(found, (Ok(wanted.0), Ok(wanted.1)), "{module}");
    }
    let absent = "a module on the way to the test is declared with no file at ";
    for module in ["ghost", "above"] {
        for arch in ARCHES {
            let Err(Fault::Read(words)) = witness(module, arch) else {
                panic!("{module} on {arch} gives an answer");
            };
            assert!(words.starts_with(absent), "{module}: {words}");
        }
    }
    let declared = required(
        &["hollow", "mixed", "outer", "outer::nested"],
        &["mixed::plain"],
        &[],
    );
    let listings: Vec<Vec<String>> = ARCHES
        .iter()
        .map(|arch| {
            lane_listing(WITNESS_ROOT, directory, &declared, arch).expect("the listing reads")
        })
        .collect();
    assert_eq!(
        listings[0],
        ["mixed::plain", "hollow::only_x86", "outer::only_x86"]
    );
    assert_eq!(listings[1], ["mixed::plain", "outer::nested::only_aarch64"]);
    let unbuilt = required(
        &["hollow", "mixed", "outer", "outer::nested"],
        &["mixed::plain"],
        &["gone", "spare", "mixed"],
    );
    let mut wanted = listings[1].clone();
    wanted.push("spare::compiled".to_owned());
    assert_eq!(
        lane_listing(WITNESS_ROOT, directory, &unbuilt, "aarch64").expect("the listing reads"),
        wanted
    );
    assert_eq!(
        lane_listing(WITNESS_ROOT, directory, &unbuilt, "x86_64").expect("the listing reads"),
        listings[0]
    );
    for (module, fault) in [
        (
            "included",
            "the build for aarch64 compiles the module included, declared unbuilt for it",
        ),
        (
            "void",
            "the build for aarch64 compiles the module void, declared unbuilt for it",
        ),
        ("absent", "the crate root declares no mod absent"),
        ("above", absent),
    ] {
        let declared = required(
            &["hollow", "mixed", "outer", "outer::nested"],
            &["mixed::plain"],
            &[module],
        );
        let found = lane_listing(WITNESS_ROOT, directory, &declared, "aarch64").expect_err(module);
        let words = match (&found, module) {
            (Fault::Lookup(words), "absent") => words,
            (Fault::Value(words), "included" | "void") => words,
            (Fault::Read(words), "above") => words,
            (other, _) => panic!("{module}: another kind of fault: {other:?}"),
        };
        assert!(words.contains(fault), "{module}: {words}");
    }
    let ignored = ["hollow::only_x86".to_owned(), "mixed::plain".to_owned()];
    assert_eq!(
        lane_ignores(WITNESS_ROOT, directory, &ignored, "x86_64").expect("reads"),
        ignored
    );
    assert_eq!(
        lane_ignores(WITNESS_ROOT, directory, &ignored, "aarch64").expect("reads"),
        ignored[1..]
    );
}

const BLOCK_ROOT: &str = concat!(
    "mod filed;\n",
    "#[cfg(test)]\nmod tests {\n",
    "    fn helper() {\n        #![cfg(target_arch = \"aarch64\")]\n    }\n",
    "    impl Shape {\n        fn method(&self) {\n            #![cfg(target_arch = \"aarch64\")]\n        }\n    }\n",
    "    #[test]\n    fn held() {}\n",
    "    mod inner {\n        #![cfg(target_arch = \"x86_64\")]\n\n        #[test]\n        fn held() {}\n    }\n",
    "}\n",
    "#[cfg(test)]\nmod shadowed {\n",
    "    struct Shape;\n    impl Shape {\n        fn held(&self) {}\n    }\n",
    "    #[cfg(target_arch = \"x86_64\")]\n    #[test]\n    fn held() {}\n",
    "}\n",
);

#[test]
fn an_inner_attribute_of_a_block_is_no_attribute_of_its_module() {
    let scratch = Scratch::new("selector-lane-block");
    write_all(
        &scratch,
        &[(
            "filed.rs",
            concat!(
                "#![cfg(not(target_arch = \"x86_64\"))]\n\nfn helper() {\n    #![cfg(target_arch = \"x86_64\")]\n}\n\n",
                "#[test]\nfn held() {}\n",
            ),
        )],
    );
    for (test, expected) in [
        ("tests::held", (true, true)),
        ("tests::inner::held", (true, false)),
        ("filed::held", (false, true)),
        ("shadowed::held", (true, false)),
    ] {
        assert_eq!(
            on_both(BLOCK_ROOT, &scratch.0, test, false),
            expected,
            "{test}"
        );
    }
}

#[test]
fn every_required_witness_names_a_source_test() {
    let (declared, _) = load_declared(&top()).expect("the checkout's inventory loads");
    let required = at(&declared, &["ordinary", "kestrike", "required", "kestrike"])
        .expect("the library's witnesses");
    let source = top().join("crates/kestrike/src");
    for module in listed_names(required, &["modules"]) {
        let path = module
            .split("::")
            .fold(source.clone(), |path, part| path.join(part));
        let files: Vec<PathBuf> = if path.is_dir() {
            let mut found = Vec::new();
            let mut pending = vec![path.clone()];
            while let Some(directory) = pending.pop() {
                for entry in fs::read_dir(&directory).expect("the directory lists") {
                    let entry = entry.expect("an entry");
                    let kind = entry.file_type().expect("the entry's type reads");
                    let entry = entry.path();
                    if kind.is_dir() {
                        pending.push(entry);
                    } else if entry.extension().is_some_and(|extension| extension == "rs") {
                        found.push(entry);
                    }
                }
            }
            found
        } else {
            vec![path.with_extension("rs")]
        };
        let tested = files
            .iter()
            .any(|file| fs::read_to_string(file).is_ok_and(|text| text.contains("#[test]")));
        assert!(tested, "{module}");
    }
    for name in listed_names(required, &["tests"]) {
        let function = name.rsplit("::").next().expect("a name");
        let scopes = module_scopes(&top(), &name, OsStr::new("kestrike")).expect("the scopes read");
        let text = scopes.first().map_or("", |scope| scope.text.as_str());
        let pattern = compiled(&format!(
            r"(?:\A|[^\p{{L}}\p{{N}}_])fn {}\(",
            regex::escape(function)
        ));
        assert!(pattern.is_match(text), "{name}");
    }
}
