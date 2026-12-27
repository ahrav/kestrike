//! A stand-in for the two tools, over the output of fio and the judge's lines that the tools' own cases record. A run of the driver over it ends and prints with no device and no fio. A sibling module's case hands it that module's table.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::super::cell::binding::{BOOT, OwnerLock};
use super::super::cell::inputs::Inputs;
use super::super::cell::measure::clock_us;
use super::super::cell::tools::{Pinned, Tools, sha256_of};
use super::super::io2::tenure_tests::{Dir, names};
use super::admission_tests::variables;
use super::conversion::Table;
use super::driver::printed;
use super::end::Stated;
use super::raw::Raw;
use super::sums::Sums;

/// An output of fio 3.32 and the seven lines that `measure-judge fio` prints for it, of the kind `made`. The stand-in prints another 90th percentile of the reads, which the recording holds equal to the 99th.
const OUTPUT: &str = include_str!("../../../../../../../kestrike-tools/tests/measure/fio.json");
const LINES: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/raw-measures.txt");

/// The bodies of the kind `io2`'s classes, at equal weights: 273,022 bytes over 274,432 in whole blocks.
const CLASSES: [(u64, u64); 4] = [(8192, 1), (15_743, 1), (241_011, 1), (8076, 1)];

/// The device number of the volume's node.
const NODE: u64 = 66_305;

/// How the stand-in's tools end.
#[derive(Clone, Copy)]
pub(in super::super) struct StandIn {
    /// The exits of `fio-run` and of `fio`. A `fio-run` of another exit than 0 writes no file.
    pub(super) exits: (i32, i32),
    /// The type of the device that the receipt states.
    pub(super) device: &'static str,
}

/// What a run over the stand-in left.
pub(in super::super) struct Ran {
    pub(in super::super) exit: i32,
    /// What the run printed on its standard output.
    pub(in super::super) printed: String,
    /// The words of each tool that started, in order, with the run's state directory written as `@STATE@`.
    pub(in super::super) words: Vec<Vec<String>>,
    /// Whether the end of the writer is proven.
    pub(super) proven: bool,
    /// The names that stand in the state directory behind the run.
    pub(super) left: Vec<String>,
}

impl StandIn {
    /// Both tools exit 0 and the receipt is the run's own.
    pub(in super::super) const WHOLE: Self = Self {
        exits: (0, 0),
        device: "block",
    };

    /// The stand-in's text, a shell script that takes the tools' words. `fio-run` writes the job text, the recorded output and a receipt of what it was handed. `fio` ends with exit 9 where its output is not the recorded one or its receipt is not the one `fio-run` wrote, and prints the recorded lines with their changed 90th percentile otherwise.
    fn script(self, dir: &Path) -> String {
        let dir = dir.to_str().expect("a path in UTF-8");
        let dir = dir.replace('\'', r"'\''");
        let ((run, judge), device) = (self.exits, self.device);
        format!(
            r#"digest() {{ sha256sum < "$1" | cut -d' ' -f1; }}
{{ printf '%s\n' "$@"; echo; }} >> '{dir}/words'
case "$2" in
fio-run)
  [ {run} -eq 0 ] || exit {run}
  echo '[prefill]' > "${{10}}"
  cat '{dir}/output' > "${{12}}"
  cat > "${{14}}" << END
{{"workload_sha256": "$(digest "$4")", "job_sha256": "$(digest "${{10}}")", "output_sha256": "$(digest "${{12}}")",
"arguments": ["$8", "--filename=node", "--size=1", "--output-format=json", "--output=${{12}}", "${{10}}"],
"device": {{"path": "$6", "rdev": {NODE}, "type": "{device}"}}}}
END
  cp "${{14}}" '{dir}/receipt'
  ;;
fio)
  [ "$(digest "$6")" = "$(digest '{dir}/output')" ] || exit 9
  [ "$(digest "$8")" = "$(digest '{dir}/receipt')" ] || exit 9
  cat '{dir}/lines'
  exit {judge}
  ;;
esac
"#
        )
    }

    /// One run of the driver over the stand-in, under `table`, in a state directory of its own whose owner lock the run holds. Its limit lies ten minutes ahead.
    pub(in super::super) fn ran(self, table: Table) -> Ran {
        let dir = Dir::new();
        let variables = variables(dir.path(), "characterization");
        let inputs = Inputs::read(&|name| variables.get(name).cloned()).expect("the inputs");
        std::fs::create_dir(&inputs.state).unwrap();
        std::fs::set_permissions(&inputs.state, PermissionsExt::from_mode(0o700)).unwrap();
        let lines = LINES.replacen("2.146", "2.000", 3);
        for (name, text) in [("output", OUTPUT), ("lines", &lines), ("fio", "")] {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        let fio = dir.path().join("fio");
        std::fs::set_permissions(&fio, PermissionsExt::from_mode(0o755)).unwrap();
        std::fs::write(&inputs.top, self.script(dir.path())).unwrap();
        // The tools are held to an owner of root or the caller, which a host's own shell need not have.
        std::fs::copy("/bin/sh", &inputs.tools).unwrap();
        let tools = Ok(Tools::pinned(&inputs.tools).expect("the stand-in's shell"));
        let lock = OwnerLock::acquire(&inputs.state).expect("the owner lock");
        let raw = Raw {
            table,
            inputs: &inputs,
            kind: "made",
            tools: &tools,
            fio: &fio,
            fio_sha256: &sha256_of(b""),
            rdev: NODE,
            node: &|| Ok(NODE),
            boot: BOOT,
            workload: &Pinned::of(b"a workload").expect("a sealed copy"),
            sealing: Some(&lock),
            limit_us: clock_us().unwrap() + 600_000_000,
            timed_us: 0,
            sums: Sums::of(&CLASSES).expect("the classes' sums"),
            install_run: 1 << 20,
        };
        let stated = Stated {
            executable_sha256: "e0e0",
            serial: "vol0123456789abcde",
            rate: 1200,
            load_start: None,
        };
        let (ended, proven) = raw.run(&stated, &mut clock_us, &|| None).expect("a run");
        let mut out = Vec::new();
        let exit = printed(&ended, &mut out);
        let state = inputs.state.to_str().expect("a path in UTF-8");
        let words = std::fs::read_to_string(dir.path().join("words")).unwrap_or_default();
        let words = words.replace(state, "@STATE@");
        let calls = words.split_terminator("\n\n");
        Ran {
            exit,
            printed: String::from_utf8(out).expect("a print in UTF-8"),
            words: calls
                .map(|call| call.lines().map(str::to_owned).collect())
                .collect(),
            proven,
            left: names(&inputs.state),
        }
    }
}

/// The lines of `printed` that open with `tag`, each with that tag and its space taken off.
pub(in super::super) fn tagged_lines<'p>(printed: &'p str, tag: &str) -> Vec<&'p str> {
    let lines = printed.lines();
    lines
        .filter_map(|line| line.strip_prefix(tag)?.strip_prefix(' '))
        .collect()
}
