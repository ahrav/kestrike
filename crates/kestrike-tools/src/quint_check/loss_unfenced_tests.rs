use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::super::super::DISPATCH;
use super::*;
use crate::python::hexdigest;

const PINNED: [[&str; 3]; 37] = [
    [
        "loss-unfenced-typecheck",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "792ae7e537a2d6828ca146cf6612b44fd659712a73ff5bfa322833cfccf4b721",
    ],
    [
        "loss-unfenced-safety-fresh",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "c92a6a9eb71ae450d793eaef7e37d76171d9aa74e2afd2ce99c72c36957d63dd",
    ],
    [
        "loss-unfenced-safety-living",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "c60966173dc6ca558c882243f24ee673a8d15d51101108f0239743efa9ee6b61",
    ],
    [
        "loss-unfenced-safety-replaced",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "0d38c74ce81da33a1e79fd45e0b79398375cc4cf88a151fede7a3e8178e8112e",
    ],
    [
        "loss-unfenced-safety-fencing",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "d8c39848200654a693b896a039936185c648c13d1cfa72ddb25b8bc0d442e168",
    ],
    [
        "loss-unfenced-safety-raced",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "9e09c04287dcc3caa5d7ffa9b902313030ae748545cd7190e585e0801c561fc1",
    ],
    [
        "loss-unfenced-safety-served",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "473011b4719051c2cc24a4328bcbd3689173d483ef378b5cfd9d0da365345525",
    ],
    [
        "loss-unfenced-safety-sealed",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "9d8424b7eb97ff185dd41c05959250797b3bc2a4db1260680e4ed0a79b9f4a9c",
    ],
    [
        "loss-unfenced-safety-exited",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "10bb7094f21364b92bea4cfcb756e7464cb8c882f320d9e8a97c8114d96b6697",
    ],
    [
        "loss-unfenced-safety-dueling",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "7042b7e5ded0a482d4efa28e6606363e2fc5d2a8f49481085f017797f065d4a9",
    ],
    [
        "loss-unfenced-reach-witnessNewShardWaits",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "940864e3489b39ccb6768eed38fd8fc146f384cdc59784a1cb6f256fccfd03ba",
    ],
    [
        "loss-unfenced-reach-witnessLivingRetained",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "f3fddcc566a6bd2f85077aed7b350acf8af9128ce239ec95cb3606f19b516dd4",
    ],
    [
        "loss-unfenced-reach-witnessSealed",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "a0cb0d7cd45ca161f671026744534a088d7098a208369a3876166d4bff270b1e",
    ],
    [
        "loss-unfenced-reach-witnessFenceBehindSeal",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "bad8ec048a656c4e4c57a416a2f98a6e9a31306d36c882910306a89a9f9c84da",
    ],
    [
        "loss-unfenced-reach-witnessSealWithdraws",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "fd2a1794270417bcddf54635e59ded4961c598ad78b8891e0c5ef7905a3eacee",
    ],
    [
        "loss-unfenced-reach-witnessSealBehindFence",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "2d318525cc49fc65df9cee370496206ae853e1a5f4e03d7945cb7f9cf86c6229",
    ],
    [
        "loss-unfenced-reach-witnessFencedRetained",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "ca4b59210d17fed7b48a711a37b955b86f7e3fa0033d82ebf7f8f19cf52ea85a",
    ],
    [
        "loss-unfenced-reach-witnessExitOverActivation",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "b3254d50dbf19c4c9139fe8723805377349d2318fb7d78ba3d5016170c26f261",
    ],
    [
        "loss-unfenced-reach-witnessSealFound",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "106b0933468dc326d3c88113c6fb965b92a1faea8acb34220e594b461364a9a2",
    ],
    [
        "loss-unfenced-reach-witnessExit",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "513519156b11af7b2572a1b61918ecb8fb8bfb33c15575143dc2b22415554dc1",
    ],
    [
        "loss-unfenced-reach-witnessFlipBehindBump",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "7a4fcf9a998197bd95262a92310c8274613d73fa7e4cf86889fc961cba2ba6b7",
    ],
    [
        "loss-unfenced-reach-witnessBumpBehindFlip",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "64ec7bcc7305d3cede2e9600f32f77e03a3ab28ace76667c1f3b9b5d2769c75e",
    ],
    [
        "loss-unfenced-reach-witnessReturnBehindDetach",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "76f401aa20ee4b4cdb1a490e3d1807d98dd415a8646f5765a1b201a9c54da339",
    ],
    [
        "loss-unfenced-reach-witnessSuccessorServes",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "99e5c4a11a229fc968e72e5f168241f11aba5a92879894f859d7944bc489a156",
    ],
    [
        "loss-unfenced-run-whole",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "852f79d64de9d1a2d51f4fb4f01cf95b6afa8ef9841297bf6d3a19f024c151af",
    ],
    [
        "loss-unfenced-run-whole-reached",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "8342c8b25536f5eec20d89f906249b81a695a7d49f8203daab5c3809f2840d31",
    ],
    [
        "loss-unfenced-run-refused-flip-retried",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "a9b7c4123a2f6e1f7bc9e171572f68121bdd9609bba80f01bb66e4078e0ba29d",
    ],
    [
        "loss-unfenced-run-refused-flip-retried-reached",
        "a25ba4d388c2c461e3d4a2ca8df78451c37cbf221b4ac3571adc13d42fe40435",
        "01a82f503165b191dad0b5e814fc70e331fa53a193169d2de02e124358410ef5",
    ],
    [
        "loss-unfenced-mutant-step-skips-seal",
        "1b71ae99e1eb66b75af89516bfab01cdd313e8672d0c17624a8632ec30c3150f",
        "085df30d697e77e10b48047db1dbb2a8ca8358878f81cf2877823d7aa22a5358",
    ],
    [
        "loss-unfenced-mutant-seal-below-next-generation",
        "d4328ddef38cde4f1c78f224afb33a120a6dee8c2b2a4dc6788eb7a4de57fea4",
        "1e726ab28fef40e379febaac5317505690824f1c5476d6ee4ba71e41bc6a79d7",
    ],
    [
        "loss-unfenced-mutant-seal-ignores-version",
        "3d4e60c0613f9f6238fcaaca0f6d07e9e3447aa63ef261c0186f26c9501b01c8",
        "b9d2cfd561ace1bc862ccb9093eb970c1b6773da48d16617619b287f5154a8e2",
    ],
    [
        "loss-unfenced-mutant-seal-drops-entries",
        "7d6f92dffba63a2d9870e478079f487494d2db74e9a94bda86070bc0f20b6bb5",
        "b9d2cfd561ace1bc862ccb9093eb970c1b6773da48d16617619b287f5154a8e2",
    ],
    [
        "loss-unfenced-mutant-step-ignores-fence",
        "81f21e5a2d9fc721f289a13e09b98a0f7f1f01776a0d96bc0639b0f7e75f9c3e",
        "cbb5efcb19d1a759964973a34053c4f7e0b781f375c095961936f8bd7b2576b7",
    ],
    [
        "loss-unfenced-mutant-step-admits-first-generation",
        "f70031682ecb04b09356f3ffd4ba67e2fd67ffa224e3d5c94d664a853ff93fb1",
        "a728bd82a8588facb4c5b6fd0afb79d9ef62a61dd6d861928f1b433203bdce0c",
    ],
    [
        "loss-unfenced-mutant-step-ignores-living-owner",
        "6bde46ee5608515e39634fcd14a20ac4d57a45678e49cb08206db27c4d888484",
        "8da49837ca0c44ece7a4f9908d94b1ec542a8150a7f7c3f3e588e224d8c27620",
    ],
    [
        "loss-unfenced-mutant-flip-ignores-version",
        "649a811ed295fba1690b57c38be3e52878d68515e7421a059a5bfb63c99a62d4",
        "2df21bbd2e8a91a77eb70359f781e42c74198cf1ec6523c15c753162f3e94716",
    ],
    [
        "loss-unfenced-mutant-step-skips-seal-replaces-fenced",
        "1b71ae99e1eb66b75af89516bfab01cdd313e8672d0c17624a8632ec30c3150f",
        "611ef4f2db5353140e55cb58e00cf3eda9acbdf0b626e600e55e8c2054cb065b",
    ],
];

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint")
}

fn model() -> String {
    std::fs::read_to_string(source().join(MODEL)).unwrap()
}

fn argv(case: &Case) -> Vec<OsString> {
    DISPATCH
        .command(
            case,
            OsStr::new("quint"),
            Path::new("/evidence"),
            Some(1),
            None,
        )
        .unwrap()
}

fn named(name: &str) -> Case {
    let cases = cases().unwrap();
    let found = cases.into_iter().find(|case| case.fields().name == name);
    found.unwrap_or_else(|| panic!("no case {name}"))
}

#[test]
fn each_case_reads_the_loss_model_the_pinned_model_and_the_pinned_frame() {
    let cases = cases().unwrap();
    let names: Vec<&str> = cases.iter().map(|c| c.fields().name.as_str()).collect();
    assert_eq!(names, PINNED.map(|row| row[0]));
    let loss = std::fs::read_to_string(source().join("loss.qnt")).unwrap();
    for (case, [name, model, frame]) in cases.iter().zip(PINNED) {
        assert!(owns(case), "{name}");
        let inputs = DISPATCH.inputs(case, &source()).unwrap();
        let [(first, read), (second, mutated), (third, framed)] = &inputs[..] else {
            panic!("{name}: {} inputs", inputs.len());
        };
        assert_eq!(
            [first.as_str(), second.as_str(), third.as_str()],
            ["loss.qnt", MODEL, "case.qnt"],
            "{name}"
        );
        assert_eq!(*read, loss, "{name}");
        assert_eq!(
            [
                hexdigest(mutated.as_bytes()).as_str(),
                hexdigest(framed.as_bytes()).as_str()
            ],
            [model, frame],
            "{name}"
        );
        let opening = "module lossCase {\n  import unfenced.* from \"./unfenced\"\n";
        assert!(framed.starts_with(opening), "{name}");
    }
}

#[test]
fn the_family_lists_the_cases_behind_the_loss_model_s_own() {
    let family = (super::super::LOSS.module.cases)(None).unwrap();
    let own = cases().unwrap();
    let at = family.iter().position(owns).unwrap();
    let (ours, behind) = family[at..].split_at(own.len());
    assert_eq!(ours, own);
    assert!(behind.iter().all(|case| !owns(case)));
    assert!(own.iter().all(|case| case.fields().family == "loss"));
}

#[test]
fn a_typecheck_names_the_model_and_a_search_its_frame_property_and_step() {
    let quint = |words: &[&str]| -> Vec<OsString> { words.iter().map(OsString::from).collect() };
    assert_eq!(
        argv(&named("loss-unfenced-typecheck")),
        quint(&["quint", "typecheck", "unfenced.qnt"])
    );
    let verify = |invariant: &str, step: &str| {
        quint(&[
            "quint",
            "verify",
            "case.qnt",
            "--main",
            "lossCase",
            "--server-endpoint",
            "127.0.0.1:1",
            "--backend",
            "tlc",
            "--tlc-config",
            "/evidence/tlc.json",
            "--invariant",
            invariant,
            "--step",
            step,
        ])
    };
    for (name, invariant, step) in [
        ("loss-unfenced-safety-raced", "rootSafety", "rooted"),
        ("loss-unfenced-reach-witnessExit", "unreached", "rooted"),
        (
            "loss-unfenced-mutant-step-skips-seal",
            "ServesOwnVolume",
            "rooted",
        ),
        ("loss-unfenced-run-whole", "runSafety", "recipe"),
        ("loss-unfenced-run-whole-reached", "runWitness", "recipe"),
        (
            "loss-unfenced-mutant-step-skips-seal-replaces-fenced",
            "exitNeedsUnfenced",
            "recipe",
        ),
    ] {
        assert_eq!(argv(&named(name)), verify(invariant, step), "{name}");
    }
}

#[test]
fn a_rooted_wrapper_pins_its_prefix_bounds_its_free_turns_and_gates_the_first_on_the_stand() {
    let root = Root {
        name: "made",
        prefix: vec!["a".into(), "b(1)".into()],
        free: 3,
        stand: "held",
    };
    assert_eq!(
        rooted(&root, false),
        concat!(
            "  action rooted = any {\n",
            "    all { turn == 0, a },\n",
            "    all { turn == 1, b(1) },\n",
            "    all { turn >= 2, turn < 5, step },\n",
            "  }\n"
        )
    );
    assert_eq!(
        rooted(&root, true),
        concat!(
            "  action rooted = any {\n",
            "    all { turn == 0, a },\n",
            "    all { turn == 1, b(1) },\n",
            "    all { turn == 2, held, step },\n",
            "    all { turn > 2, turn < 5, step },\n",
            "  }\n"
        )
    );
}

#[test]
fn each_search_declares_its_bound_and_a_mutation_search_starts_from_its_root_s_stand() {
    let roots = roots();
    let bound = |case: &Case| forms::setting(case, "BOUND", "").to_owned();
    for root in &roots {
        let len = root.prefix.len();
        let limit = len + root.free;
        let safety = named(&format!("loss-unfenced-safety-{}", root.name));
        let f = safety.fields();
        assert_eq!(bound(&safety), limit.to_string(), "{}", root.name);
        assert_eq!(
            f.depth.as_ref().map(Depth::as_str),
            Some((limit + 1).to_string().as_str())
        );
        let checked = format!("(turn == {len} implies ({}))", root.stand);
        assert!(f.extra.contains(&checked), "{}", root.name);
        let free = format!("    all {{ turn >= {len}, turn < {limit}, step }},\n");
        assert!(f.extra.contains(&free), "{}", root.name);
    }
    for &(name, statement, root, _) in MUTANTS {
        let root = find(&roots, root).unwrap();
        let len = root.prefix.len();
        let case = named(&format!("loss-unfenced-mutant-{name}"));
        let f = case.fields();
        let gate = format!("    all {{ turn == {len}, {}, step }},\n", root.stand);
        assert!(f.extra.contains(&gate), "{name}");
        assert_eq!(f.invariant.as_deref(), Some(statement), "{name}");
        assert_eq!(f.after, Some((len + 1).into()), "{name}");
        assert_eq!(f.mutations.len(), 1, "{name}");
    }
    for &(witness, root) in WITNESSES {
        let root = find(&roots, root).unwrap();
        let case = named(&format!("loss-unfenced-reach-{witness}"));
        let f = case.fields();
        assert_eq!(f.after, Some((root.prefix.len() + 1).into()), "{witness}");
        assert!(
            f.extra
                .ends_with(&format!("  val unreached = not({witness})\n"))
        );
    }
}

#[test]
fn the_model_defines_each_witness_each_statement_and_each_mutation_target_once() {
    let model = model();
    let mut defined: Vec<&str> = forms::witnesses(&model).collect();
    let mut declared: Vec<&str> = WITNESSES.iter().map(|&(witness, _)| witness).collect();
    defined.sort_unstable();
    declared.sort_unstable();
    assert_eq!(defined, declared);
    for &(name, statement, _, (old, new)) in MUTANTS {
        let definition = format!("  val {statement} = ");
        assert_eq!(model.matches(&definition).count(), 1, "{name}");
        assert_eq!(model.matches(old).count(), 1, "{name}");
        assert_ne!(old, new, "{name}");
    }
    let last = named("loss-unfenced-mutant-step-skips-seal-replaces-fenced");
    let f = last.fields();
    assert_eq!(f.mutations, [pair(SKIPS_SEAL.0, SKIPS_SEAL.1)]);
    assert_eq!(f.trace, Some((f.recipe.len() + 1).into()));
    assert_eq!(f.recipe, fenced_behind_read());
}
