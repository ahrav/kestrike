use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::super::super::DISPATCH;
use super::*;
use crate::python::hexdigest;

const PINNED: [[&str; 3]; 57] = [
    [
        "loss-unfenced-typecheck",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "792ae7e537a2d6828ca146cf6612b44fd659712a73ff5bfa322833cfccf4b721",
    ],
    [
        "loss-unfenced-safety-fresh",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "c92a6a9eb71ae450d793eaef7e37d76171d9aa74e2afd2ce99c72c36957d63dd",
    ],
    [
        "loss-unfenced-safety-living",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "c60966173dc6ca558c882243f24ee673a8d15d51101108f0239743efa9ee6b61",
    ],
    [
        "loss-unfenced-safety-replaced",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "0d38c74ce81da33a1e79fd45e0b79398375cc4cf88a151fede7a3e8178e8112e",
    ],
    [
        "loss-unfenced-safety-fencing",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "d8c39848200654a693b896a039936185c648c13d1cfa72ddb25b8bc0d442e168",
    ],
    [
        "loss-unfenced-safety-raced",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "a0fade5bbc23d6c81911028dae91624c56021d166d1a90ec3f676d3abfe4f2be",
    ],
    [
        "loss-unfenced-safety-served",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "473011b4719051c2cc24a4328bcbd3689173d483ef378b5cfd9d0da365345525",
    ],
    [
        "loss-unfenced-safety-sealed",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "0bdeca767a9014598d0dddaaf44c48b0f97d9c6d45b9a35782328f46e5fd2bd6",
    ],
    [
        "loss-unfenced-safety-exited",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "a572da383f596d6420195b0988ee5cefe76b53c8021360ccfe5ffce6104951a3",
    ],
    [
        "loss-unfenced-safety-dueling",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "0bcd4cccdb94932fcf3a39b38fed5e559dd04f3dc57e3997875d9f2ed5b30651",
    ],
    [
        "loss-unfenced-safety-spared",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "4f73a7fa3da908e0c6ff88c68d07daedd587f3e6216b1e2a8c04b6ed3068d7cb",
    ],
    [
        "loss-unfenced-safety-holding",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "82288896e39145d4e532248b6fad22bc065954b324c0ad5b2c636d3d75828ecd",
    ],
    [
        "loss-unfenced-safety-lossy",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "8ac78fa991076f7576c0b87c121aa576d8282924c8965bcc2c70eef0932aef88",
    ],
    [
        "loss-unfenced-safety-dying",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "8a30f681b7124e97380455d87b2deda4fbcc7d92e4b7b5dead768f5012c791e9",
    ],
    [
        "loss-unfenced-reach-witnessNewShardWaits",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "940864e3489b39ccb6768eed38fd8fc146f384cdc59784a1cb6f256fccfd03ba",
    ],
    [
        "loss-unfenced-reach-witnessLivingRetained",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "f3fddcc566a6bd2f85077aed7b350acf8af9128ce239ec95cb3606f19b516dd4",
    ],
    [
        "loss-unfenced-reach-witnessSealed",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "a0cb0d7cd45ca161f671026744534a088d7098a208369a3876166d4bff270b1e",
    ],
    [
        "loss-unfenced-reach-witnessFenceBehindSeal",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "d52f291cb6905cd91da8ef536f1d35ed25c762a4983cd89ffcb681ca2bdb340e",
    ],
    [
        "loss-unfenced-reach-witnessSealWithdraws",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "3fc88e2fad355dfc611a542466ec698b2f6c5b5d09bd8edf1f176f2e99e2dc9c",
    ],
    [
        "loss-unfenced-reach-witnessSealBehindFence",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "75207b82eed1fd3d34dd4fdc655dc35d9c1bdc99bca5c3a95472b20664be21e8",
    ],
    [
        "loss-unfenced-reach-witnessFencedRetained",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "91b0735cc95240a6713da2da98e41e15ed789ce077526a9ae2b913139af6e2ca",
    ],
    [
        "loss-unfenced-reach-witnessExitOverActivation",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "a1092b0af0d04159547e47fac89f70606f40dc5861786540ad463d8ebe5ceffe",
    ],
    [
        "loss-unfenced-reach-witnessSealFound",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "eb27d8f91c24e8240cd8468fda9b1487bb20e79a70c8cc32467097df4ea2beec",
    ],
    [
        "loss-unfenced-reach-witnessExit",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "30ffda13e7926175e0056bbea03a8a7439b1205a39ae468660de7fb955bd5ceb",
    ],
    [
        "loss-unfenced-reach-witnessFlipBehindBump",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "d9c5c330f3b57c09c1e8d312a5e59e6eae43156fb0f7fc557caecbe803f3f485",
    ],
    [
        "loss-unfenced-reach-witnessBumpBehindFlip",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "52960fffb3d434789353bacd042fdb9600de40d3933c318a9d13c40fd8c66309",
    ],
    [
        "loss-unfenced-reach-witnessReturnBehindDetach",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "df7fe902e5315215d9c52456fa7562c8d67c8dfabacbd1de2e6cc669476b3b8c",
    ],
    [
        "loss-unfenced-reach-witnessSuccessorServes",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "e50dfd34999b426684d1a16b5c1ae8ddaf9c3daa0286b2efc796eeec055f560a",
    ],
    [
        "loss-unfenced-reach-witnessSealedRespared",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "2ef25235e2fda8468dfa6cd87187f81e9bcd684d2e94cc207a053b2e0481dfe7",
    ],
    [
        "loss-unfenced-reach-witnessOwnerReturnsUnderMove",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "d36c878c5ce97fb717cb8a739d6119a5252a06f0eb7681f5c987e8e0f087ff4b",
    ],
    [
        "loss-unfenced-reach-witnessHoldStopsSeal",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "5fde3e76d8664309939c58dbc991596c3e22b218be329d0b31a1a3ef5847872e",
    ],
    [
        "loss-unfenced-reach-witnessSealStopsHold",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "f3b32809f89830f85a1a0be69c7469eb468cd8e5fa831d71df17ca3cb4a89081",
    ],
    [
        "loss-unfenced-reach-witnessExitEnded",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "522c0eff26d484f681baf25fe9d71d7323df27e2586015a5793d20d5fc635935",
    ],
    [
        "loss-unfenced-run-whole",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "f19ba614c7d8bfcbac33d169ddfd2a5315195ffa02ff4c5d2d3bb17dd6a8cfe8",
    ],
    [
        "loss-unfenced-run-whole-reached",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "f064db04885a548833e1ad922fb8a0bd18f85313835ce2ee76b34be3a0db1446",
    ],
    [
        "loss-unfenced-run-refused-flip-retried",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "1403d610907e9266efa2f8ad5cf3fcacd58fc5510c7987df50bea9fe4c769246",
    ],
    [
        "loss-unfenced-run-refused-flip-retried-reached",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "dd17390b3d5562968b333ef2438b2c5e315eb57786710050a7704c20617bcebb",
    ],
    [
        "loss-unfenced-run-loss-road-behind-a-fence",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "9d0ccff6a6ae0180eb339cc0a2fea32cbb43f3ed9b4fe405c5bc589e66bf6538",
    ],
    [
        "loss-unfenced-run-loss-road-behind-a-fence-reached",
        "44dfc61c69f36216c6994cdcbbf4acbcb8b8ed289aecc7ee3a5b690816ecb041",
        "8edfa31552ac2ddfd14484df2a35a06b94665882e077250b5cc302da8e1c2baf",
    ],
    [
        "loss-unfenced-mutant-step-skips-seal",
        "2aa6909a9043f55b4a5f0fb9b8cf2c9d691039699bf957708afd0a4acd3e3ec5",
        "085df30d697e77e10b48047db1dbb2a8ca8358878f81cf2877823d7aa22a5358",
    ],
    [
        "loss-unfenced-mutant-seal-below-next-generation",
        "867303d8362b4c45acf66e79e08064d871c18316e08d4bdd69f2472483716386",
        "71ea2c672ffe0ccad136900cf2660aed73875ff8011aaac650525a11559ab921",
    ],
    [
        "loss-unfenced-mutant-seal-ignores-version",
        "8437d8f9ea4f9d969f322cbb19d0179197dd6f5c4aa297a0127b1a23391f00ae",
        "b9d2cfd561ace1bc862ccb9093eb970c1b6773da48d16617619b287f5154a8e2",
    ],
    [
        "loss-unfenced-mutant-seal-drops-entries",
        "086614755ff88d87b28c95e09ab36d951cc9cfe6cbdf65b759b1ec7a22b21694",
        "b9d2cfd561ace1bc862ccb9093eb970c1b6773da48d16617619b287f5154a8e2",
    ],
    [
        "loss-unfenced-mutant-step-ignores-fence",
        "968d66976462c803878f6f9f936d9e56c9150a3d82d6e1ce4145bd11bca28955",
        "cbb5efcb19d1a759964973a34053c4f7e0b781f375c095961936f8bd7b2576b7",
    ],
    [
        "loss-unfenced-mutant-step-admits-first-generation",
        "14d09e41cf11481d1259386c749e131eb20c1fc5ec4a82a6e08c2b94be48d9cb",
        "a728bd82a8588facb4c5b6fd0afb79d9ef62a61dd6d861928f1b433203bdce0c",
    ],
    [
        "loss-unfenced-mutant-step-ignores-living-owner",
        "ca048ac7f35a9dd5e3c5b453f3dc7528a9ee837e33023fee655ae0370d1bdf21",
        "8da49837ca0c44ece7a4f9908d94b1ec542a8150a7f7c3f3e588e224d8c27620",
    ],
    [
        "loss-unfenced-mutant-flip-ignores-version",
        "13dcacb07258660c25c2aaec30a2e5695df42084ed41884b32ac2a4628e5845b",
        "be5ac41a81bac383fc2bf1a5b165aa83f719d8265012ac662b1cb5ac80c40693",
    ],
    [
        "loss-unfenced-mutant-step-detaches-unsealed-beside-lost-volume",
        "25f0970299ce48cde065e11ce7aed9cab19690498ba829e5b127581c9c99968c",
        "39124d01de46155f9f5d91db3b02e4a992693c39adb1909b2844d308d20f178c",
    ],
    [
        "loss-unfenced-mutant-withdrawal-keeps-page-version",
        "99edbc03a67e614a0dec9c157cbeda43e0e8801bfa0ecfcb3755e93a379e1137",
        "893814913cd139496a4451429b1a9ebd19736129c533a2bb425a56323a74009c",
    ],
    [
        "loss-unfenced-mutant-seal-ignores-move",
        "42b8646b32bdb1e3cdb938d0e1e73ce5adefa518c4e3cb4fac774d4797f0fe32",
        "893814913cd139496a4451429b1a9ebd19736129c533a2bb425a56323a74009c",
    ],
    [
        "loss-unfenced-mutant-seal-ignores-withdrawn-spare",
        "2fc331e1e2613011c6693170df4e3a98afe29dacad7a64fdb4fb9316f620c704",
        "893814913cd139496a4451429b1a9ebd19736129c533a2bb425a56323a74009c",
    ],
    [
        "loss-unfenced-mutant-seal-writes-no-receipt-back",
        "6faada6f709e1ca132c02b32517b6f798440d0f7a22e91c855750c46dc4216dc",
        "059b4d697562e0386c4baffccd335bd6754cbd5fbd4d4fae629e3781552d38d9",
    ],
    [
        "loss-unfenced-mutant-hold-writes-no-page-back",
        "0be5a196f6f13ed0606423fa21649d496b6b3a91948994dd46756e4f94966116",
        "059b4d697562e0386c4baffccd335bd6754cbd5fbd4d4fae629e3781552d38d9",
    ],
    [
        "loss-unfenced-mutant-end-ignores-volume-loss",
        "00fb05f0d30f5af5e04a4626e110444b8fedb67e27f55e31fc1b3dcc5366a6b1",
        "085df30d697e77e10b48047db1dbb2a8ca8358878f81cf2877823d7aa22a5358",
    ],
    [
        "loss-unfenced-mutant-end-displaces-served-volume",
        "00fb05f0d30f5af5e04a4626e110444b8fedb67e27f55e31fc1b3dcc5366a6b1",
        "085df30d697e77e10b48047db1dbb2a8ca8358878f81cf2877823d7aa22a5358",
    ],
    [
        "loss-unfenced-mutant-fence-adopts-no-entry",
        "e7adde8cbc0243d2ecf4aa65606c7299da4038a95ddee132f0375d12d1e0679a",
        "b9d2cfd561ace1bc862ccb9093eb970c1b6773da48d16617619b287f5154a8e2",
    ],
    [
        "loss-unfenced-mutant-step-skips-seal-replaces-fenced",
        "2aa6909a9043f55b4a5f0fb9b8cf2c9d691039699bf957708afd0a4acd3e3ec5",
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
    let loss = forms::undocumented(&std::fs::read_to_string(source().join("loss.qnt")).unwrap());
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
        moves: "step",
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
        let moves = root.moves;
        let free = format!("    all {{ turn >= {len}, turn < {limit}, {moves} }},\n");
        assert!(f.extra.contains(&free), "{}", root.name);
    }
    for &(name, statement, root, _) in MUTANTS {
        let root = find(&roots, root).unwrap();
        let len = root.prefix.len();
        let case = named(&format!("loss-unfenced-mutant-{name}"));
        let f = case.fields();
        let (stand, moves) = (root.stand, root.moves);
        let gate = format!("    all {{ turn == {len}, {stand}, {moves} }},\n");
        assert!(f.extra.contains(&gate), "{name}");
        assert_eq!(f.invariant.as_deref(), Some(statement), "{name}");
        assert_eq!(f.after, Some((len + 1).into()), "{name}");
        assert_eq!(f.mutations.len(), 1, "{name}");
    }
    let spared: Vec<&str> = (roots.iter().filter(|root| root.moves != "step"))
        .map(|root| root.name)
        .collect();
    assert_eq!(spared, ["spared", "holding"]);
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
