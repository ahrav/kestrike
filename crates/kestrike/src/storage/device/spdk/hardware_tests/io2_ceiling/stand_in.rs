//! A stand-in for the two tools, over the output of fio and the judge's lines that the tools' own cases record. A run of the driver over it ends and prints with no device and no fio. A sibling module's case hands it that module's table.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::super::cell::binding::{self, BOOT, OwnerLock};
use super::super::cell::commands::own_euid;
use super::super::cell::inputs::Inputs;
use super::super::cell::measure::clock_us;
use super::super::cell::state;
use super::super::cell::tools::{Clock, Pinned, Tools, children_awaited, sha256_of};
use super::super::io2::tenure_tests::{Dir, names};
use super::admission::raw_depth;
use super::admission_tests::variables;
use super::conversion::{Table, table_admitted};
use super::driver::lines_written;
use super::end::Stated;
use super::own_node::Standing;
use super::raw::Raw;
use super::sums::Sums;

/// An output of fio 3.32 and the seven lines that `measure-judge fio` prints for it, of the kind `made`. The stand-in prints another 90th percentile of the reads, which the recording holds equal to the 99th.
pub(super) const OUTPUT: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/fio.json");
pub(super) const LINES: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/raw-measures.txt");

/// The recorded line of the reads' 90th percentile.
const P90: &str =
    r#"MEASURE {"target": "made.raw-read-p90", "value": 2.146, "low": 2.146, "high": 2.146}"#;

/// The bodies of the kind `io2`'s classes, at equal weights: 273,022 bytes over 274,432 in whole blocks.
const CLASSES: [(u64, u64); 4] = [(8192, 1), (15_743, 1), (241_011, 1), (8076, 1)];

/// The device number of the volume's node.
pub(super) const NODE: u64 = 66_305;

/// The device's word in the stand-in's receipt and in the file name of its arguments: the name of a descriptor, as a `fio-run` that holds its device hands fio one. The stand-in opens no device, so the name leads to none.
const WORD: &str = "/proc/self/fd/0/3";

/// How the stand-in's tools end.
#[derive(Clone, Copy)]
pub(in super::super) struct StandIn {
    /// The exits of `fio-run` and of `fio`. A `fio-run` of another exit than 0 writes its job text and its output and no receipt.
    pub(super) exits: (i32, i32),
    /// The type of the device that the receipt states.
    pub(super) device: &'static str,
    /// What `fio-run` does behind its output, a line of the shell's in which `$dir` is the scratch directory that holds the state directory `state`.
    pub(super) late: &'static str,
    /// The driver's wait for what `fio-run` left. A process that has other children hands in none that waits.
    pub(super) childless: fn(Clock<'_>) -> Result<(), String>,
    /// The driver's look at the node's name behind `fio-run`.
    pub(super) node: fn() -> Result<u64, String>,
    /// What makes the run's own node. No process but root makes a device node, so the stand-in makes a file that holds the number and reads it back as such a node.
    pub(super) make: fn(&Path, u64) -> Result<Standing, String>,
}

/// What a run over the stand-in left.
pub(in super::super) struct Ran {
    pub(in super::super) exit: i32,
    /// What the run printed on its standard output.
    pub(in super::super) printed: String,
    /// The words of each tool that started, in order, with the run's state directory written as `@STATE@` and the scratch directory above it as `@ROOT@`.
    pub(in super::super) words: Vec<Vec<String>>,
    /// The receipt that `fio-run` wrote, or nothing where it wrote none.
    pub(super) receipt: Option<String>,
    /// What `fio-run` read at the name that it was handed as its device, which its receipt states as the device's number, or nothing where no file stood there.
    pub(super) reached: String,
    /// Whether the end of the writers is proven.
    pub(super) proven: bool,
    /// The run's mark as it stood when `fio-run` started, and as it stands in the locked directory behind the run.
    pub(super) marked: Option<String>,
    pub(super) kept: Option<String>,
    /// The names that stand in the locked directory behind the run.
    pub(super) left: Vec<String>,
}

impl StandIn {
    /// Both tools exit 0, `fio-run` leaves no process, and the receipt is the run's own.
    pub(in super::super) const WHOLE: Self = Self {
        exits: (0, 0),
        device: "block",
        late: ":",
        childless: |_| Ok(()),
        node: || Ok(NODE),
        make: |at, rdev| {
            std::fs::write(at, rdev.to_string()).expect("the file for the node");
            Ok(Standing {
                mode: libc::S_IFBLK | 0o600,
                rdev,
                owner: own_euid(),
            })
        },
    };

    /// The stand-in's text, a shell script that takes the tools' words. `fio-run` ends with exit 9 where a name it is to write is not one of a run's own in the state directory, so no other word of a run is opened for writing. It keeps a copy of the run's mark and of what stands at the device's name, and writes the job text, the recorded output and a receipt of what it was handed and of [`WORD`], in the form of the tool's own. The tools' judge takes no such receipt with that output: among other things, the job text is not the one that the workload derives, and the recorded output names `/dev/made` where the receipt names [`WORD`] and states another workload's digest in its jobs. The stand-in's `fio` makes none of those checks: it ends with exit 9 where its output is not the recorded one or its receipt is not the one `fio-run` wrote, and prints the recorded lines with their changed 90th percentile otherwise. A step of the script that fails ends it with exit 9 as well.
    fn script(self, dir: &Path) -> String {
        let dir = dir.to_str().expect("a path in UTF-8");
        let dir = dir.replace('\'', r"'\''");
        let ((run, judge), device, late) = (self.exits, self.device, self.late);
        format!(
            r#"dir='{dir}'
digest() {{ sum=$(sha256sum < "$1") && echo "${{sum%% *}}"; }}
{{ printf '%s\n' "$@" && echo; }} >> "$dir/words" || exit 9
case "$2" in
fio-run)
  for made in "${{10}}" "${{12}}" "${{14}}"; do
    case "$made" in "$dir"/state/cell-raw-*) ;; *) exit 9 ;; esac
  done
  cat "$dir/state/cell-unstopped" > "$dir/marked" && echo '[prefill]' > "${{10}}" || exit 9
  reached=$(cat "$6" 2> /dev/null)
  printf '%s' "$reached" > "$dir/reached" || exit 9
  cat "$dir/output" > "${{12}}" || exit 9
  workload=$(digest "$4") && job=$(digest "${{10}}") && output=$(digest "${{12}}") || exit 9
  {{
    {late}
  }} || exit 9
  [ {run} -eq 0 ] || exit {run}
  cat > "${{14}}" << END || exit 9
{{"form": 1, "workload_sha256": "$workload", "job_sha256": "$job",
"arguments": ["$8", "--filename={WORD}", "--size=1073741824", "--output-format=json", "--output=${{12}}", "${{10}}"],
"device": {{"path": "$6", "word": "{WORD}", "dev": 5, "ino": 77, "rdev": $reached, "type": "{device}", "length": 1073745920}},
"output_sha256": "$output", "status": 0}}
END
  cp "${{14}}" "$dir/receipt" || exit 9
  ;;
fio)
  cmp -s "$6" "$dir/output" && cmp -s "$8" "$dir/receipt" || exit 9
  cat "$dir/lines" || exit 9
  exit {judge}
  ;;
esac
"#
        )
    }

    /// The inputs of a run in the scratch directory `dir`, whose device is the name `node` in it, where nothing stands, and its tools, the host's shell over the stand-in's text.
    pub(super) fn written(self, dir: &Path) -> (Inputs, Tools) {
        // A child of a process that ignores `SIGCHLD` leaves no status to collect.
        assert_eq!(children_awaited(), Ok(()));
        let variables = variables(dir, "characterization");
        let read = Inputs::read(&|name| variables.get(name).cloned()).expect("the inputs");
        let device = dir.join("node");
        let inputs = Inputs { device, ..read };
        std::fs::create_dir(&inputs.state).unwrap();
        std::fs::set_permissions(&inputs.state, PermissionsExt::from_mode(0o700)).unwrap();
        let recorded = LINES.lines().filter(|line| *line == P90).count();
        assert_eq!(recorded, 1, "premise: the recorded 90th percentile");
        let lines = LINES.replacen(P90, &P90.replace("2.146", "2.000"), 1);
        let texts = [
            ("output", OUTPUT),
            ("lines", &lines),
            ("fio", ""),
            ("words", ""),
        ];
        for (name, text) in texts {
            std::fs::write(dir.join(name), text).unwrap();
        }
        std::fs::set_permissions(dir.join("fio"), PermissionsExt::from_mode(0o755)).unwrap();
        std::fs::write(&inputs.top, self.script(dir)).unwrap();
        // The tools are held to an owner of root or the caller, which a host's own shell need not have.
        std::fs::copy("/bin/sh", &inputs.tools).unwrap();
        let tools = Tools::pinned(&inputs.tools).expect("the stand-in's shell");
        (inputs, tools)
    }

    /// One run of the driver over the stand-in, under `table`, in a state directory of its own whose owner lock the run holds. Its limit lies ten minutes ahead.
    pub(in super::super) fn ran(self, table: Table) -> Ran {
        assert_eq!(table_admitted(table), Ok(()));
        self.entered(table, |_| ()).expect("a run")
    }

    /// [`ran`](Self::ran) with `ahead` done in the state directory behind the lock's acquisition, or the refusal of the run with the names that it leaves there.
    pub(super) fn entered(
        self,
        table: Table,
        ahead: impl FnOnce(&Path),
    ) -> Result<Ran, (String, Vec<String>)> {
        let dir = Dir::new();
        let (inputs, tools) = self.written(dir.path());
        let workload = std::fs::read(&inputs.workload).unwrap();
        let lock = OwnerLock::acquire(&inputs.state).expect("the owner lock");
        ahead(&inputs.state);
        let raw = Raw {
            table,
            inputs: &inputs,
            kind: "made",
            tools: &Ok(tools),
            fio: &dir.path().join("fio"),
            fio_sha256: &sha256_of(b""),
            rdev: NODE,
            make: &self.make,
            owner: own_euid(),
            node: &self.node,
            childless: &self.childless,
            boot: BOOT,
            wall: &|| Some(1_700_000_600_000_000),
            workload: &Pinned::of(&workload).expect("a sealed copy"),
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
            host_class: Some("made.metal".to_owned()),
            length: 1_073_745_920,
            wall_start_us: Some(1_700_000_000_000_000),
            raw_depth: &raw_depth(&workload),
        };
        let ran = raw.run(&stated, &mut clock_us, &|| None);
        let (ended, proven) = ran.map_err(|refused| (refused, names(&inputs.state)))?;
        let mut out = Vec::new();
        lines_written(&ended, &mut out).expect("a print");
        let [state, root] = [&inputs.state, dir.path()].map(|path| path.to_str().expect("UTF-8"));
        let words = std::fs::read_to_string(dir.path().join("words")).expect("the tools' words");
        let words = words.replace(state, "@STATE@").replace(root, "@ROOT@");
        let calls = words.split_terminator("\n\n");
        let held = binding::held_state(&lock);
        let left = names(&held);
        let text = |path: &Path| match std::fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => panic!("{}: {error}", path.display()),
        };
        let kept = text(&held.join("cell-unstopped"));
        // The cell keeps the file of a mark that stands open for its process, which outlives this run. The call lets go of it, also where it refuses the removal of another writer's file.
        drop(state::remove_own(&held, "cell-unstopped"));
        Ok(Ran {
            exit: ended.exit,
            printed: String::from_utf8(out).expect("a print in UTF-8"),
            words: calls
                .map(|call| call.lines().map(str::to_owned).collect())
                .collect(),
            proven,
            marked: text(&dir.path().join("marked")),
            receipt: text(&dir.path().join("receipt")),
            reached: text(&dir.path().join("reached")).unwrap_or_default(),
            kept,
            left,
        })
    }
}

/// The lines of `printed` that open with `tag`, each with that tag and its space taken off.
pub(in super::super) fn tagged_lines<'p>(printed: &'p str, tag: &str) -> Vec<&'p str> {
    let lines = printed.lines();
    lines
        .filter_map(|line| line.strip_prefix(tag)?.strip_prefix(' '))
        .collect()
}
