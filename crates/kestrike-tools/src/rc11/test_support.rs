//! Scratch checkouts and evidence directories for the rc11 judge's cases. A [`Top`] holds a copy of
//! the checkout's declaration, litmus files and the committed files a receipt binds, so a case edits
//! its copy and leaves the checkout's files as they are.

use std::fs;
use std::path::{Path, PathBuf};

use super::{RC11, Set};
use crate::json::{Object, Value, parse};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;

pub(crate) fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub(crate) fn declaration() -> Value {
    declaration_of(&RC11)
}

pub(crate) fn declaration_of(set: &Set) -> Value {
    let text = fs::read_to_string(checkout().join(set.expected)).expect("the declaration reads");
    parse(&text).expect("the declaration parses")
}

pub(crate) fn tests(expected: &Value) -> &Object {
    match expected {
        Value::Object(expected) => match expected.get("tests") {
            Some(Value::Object(tests)) => tests,
            _ => panic!("the declaration holds tests"),
        },
        _ => panic!("the declaration is an object"),
    }
}

pub(crate) fn field<'v>(declared: &'v Value, key: &str) -> &'v str {
    match declared {
        Value::Object(declared) => match declared.get(key) {
            Some(Value::String(text)) => text.to_str().expect("a declared field is UTF-8"),
            _ => panic!("the test declares {key}"),
        },
        _ => panic!("a test is an object"),
    }
}

pub(crate) struct Top {
    _scratch: Scratch,
    set: &'static Set,
    pub(crate) path: PathBuf,
    pub(crate) evidence: PathBuf,
}

impl Top {
    /// `new` copies the declaration, the litmus files and the three committed files a receipt binds
    /// into a scratch top, and makes an empty `evidence` directory beside it.
    pub(crate) fn new(label: &str) -> Self {
        Self::of(&RC11, label)
    }

    pub(crate) fn of(set: &'static Set, label: &str) -> Self {
        let scratch = Scratch::new(label);
        let path = scratch.0.join("top");
        let source = checkout();
        fs::create_dir_all(path.join(set.litmus)).expect("the litmus directory is made");
        fs::create_dir_all(path.join("scripts")).expect("the scripts directory is made");
        fs::create_dir_all(
            path.join(set.expected)
                .parent()
                .expect("a directory holds the declaration"),
        )
        .expect("the declaration's directory is made");
        for file in [
            set.expected,
            "scripts/test-inventory.json",
            "scripts/test-registry.json",
            "verification/obligations.json",
        ] {
            fs::copy(source.join(file), path.join(file)).expect("a committed file copies");
        }
        for entry in fs::read_dir(source.join(set.litmus)).expect("the litmus directory lists") {
            let name = entry.expect("an entry lists").file_name();
            fs::copy(
                source.join(set.litmus).join(&name),
                path.join(set.litmus).join(&name),
            )
            .expect("a litmus file copies");
        }
        let evidence = scratch.0.join("evidence");
        fs::create_dir(&evidence).expect("the evidence directory is made");
        Self {
            _scratch: scratch,
            set,
            path,
            evidence,
        }
    }

    pub(crate) fn litmus(&self, name: &str) -> PathBuf {
        self.path
            .join(self.set.litmus)
            .join(format!("{name}.litmus"))
    }

    pub(crate) fn write_declaration(&self, expected: &Value) {
        fs::write(
            self.path.join(self.set.expected),
            crate::json::text(expected),
        )
        .expect("the declaration is written");
    }

    /// `evidence_for` writes the identity of this top's litmus files and, for each declared test, a
    /// run record: the output `edit` returns for the test's [`output`], exit status 0 and the lane's
    /// command, with the litmus path under this top.
    pub(crate) fn evidence_for(&self, edit: &dyn Fn(&str, String) -> String) {
        let expected =
            parse(&fs::read_to_string(self.path.join(self.set.expected)).expect("reads"))
                .expect("the declaration parses");
        let mut digests = Object::new();
        for (name, _) in tests(&expected).iter() {
            let bytes = fs::read(self.litmus(name.to_str().expect("ASCII"))).expect("reads");
            digests.insert(name.clone(), Value::String(hexdigest(&bytes).into()));
        }
        let closure = match &expected {
            Value::Object(expected) => expected.get("closure").cloned().expect("a closure"),
            _ => unreachable!("the declaration is an object"),
        };
        let identity = format!(
            "{{\"version\": \"7.58, Rev: exported\", \"binary\": {{\"path\": \"/bin/herd7\", \"sha256\": \"{}\"}}, \
             \"libdir\": \"/lib/herd\", \"closure\": {}, \"tests\": {}}}",
            "0".repeat(64),
            crate::json::text(&closure),
            crate::json::text(&Value::Object(digests))
        );
        fs::write(self.evidence.join("identity.json"), identity).expect("writes");
        fs::write(
            self.evidence.join("pins.txt"),
            format!("- herd7 7.58, Rev: exported; sha256 {}\n", "0".repeat(64)),
        )
        .expect("writes");
        for (name, declared) in tests(&expected).iter() {
            let name = name.to_str().expect("ASCII");
            let text = edit(name, output(name, declared));
            fs::write(self.evidence.join(format!("herd-{name}.txt")), text).expect("writes");
            fs::write(self.evidence.join(format!("herd-{name}.exit")), "0\n").expect("writes");
            let argv = self.argv(name, &expected);
            fs::write(self.evidence.join(format!("herd-{name}.argv")), argv).expect("writes");
        }
    }

    pub(crate) fn argv(&self, name: &str, expected: &Value) -> String {
        let mut lines = vec!["/bin/herd7".to_owned()];
        if let Value::Object(expected) = expected
            && let Some(Value::Array(options)) = expected.get("options")
        {
            lines.extend(options.iter().map(|option| match option {
                Value::String(option) => option.to_string(),
                _ => panic!("an option is a string"),
            }));
        }
        lines.extend(["-show", "prop", "-o", "/e/graphs"].map(str::to_owned));
        lines.push(self.litmus(name).display().to_string());
        lines.join("\n") + "\n"
    }
}

/// `output` formats one declared test's herd7 7.58 output: for outcome `Sometimes` the verdict `Ok` and
/// one positive, otherwise `No` and none, and always 3 negatives.
fn output(name: &str, declared: &Value) -> String {
    let sometimes = field(declared, "outcome") == "Sometimes";
    let positive = u64::from(sometimes);
    let verdict = if sometimes { "Ok" } else { "No" };
    let observation = if sometimes { "Sometimes" } else { "Never" };
    let condition = field(declared, "condition");
    [
        format!("Test {name} Allowed"),
        "States 4".to_owned(),
        "0:r0=0; 1:r0=0;".to_owned(),
        verdict.to_owned(),
        "Witnesses".to_owned(),
        format!("Positive: {positive} Negative: 3"),
        format!("Condition {condition}"),
        format!("Observation {name} {observation} {positive} 3"),
        format!("Time {name} 0.00"),
        "Hash=0123abcd".to_owned(),
        String::new(),
    ]
    .join("\n")
}
