"""Texts of the committed runbooks and of the code they describe, each pinned beside the other.

The cases cover the read profile of every AWS command, the bind runbook and the read
`scripts/bind-holders.sh` makes ahead of a bind (run over trees shaped as `/sys` and `/proc`), and the
steps of the wave, the rollback, the handoff, the holds, the zone return, the host change and the
cleanup."""

from readiness_tests.support import *


class Runbooks(RunbookCase):
    def test_a_committed_runbook_passes_its_read_profile_first_to_every_aws_command(self):
        profiles = {"ec2": "--profile {ec2_read_profile}", "dynamodb": "--profile {store_read_profile}"}

        def commands(text):
            # A command starts at the word `aws` that a blank, a tab or the end of its line follows, and runs to the
            # next such word, or to the end of its line or of its code span. A line that ends in a backslash is joined
            # to the next with nothing between them, as the shell joins it, and no other line continues. The word
            # starts a command wherever it stands, inside a quoted word and behind a path too: the rule cannot tell
            # `echo '...'` from `sh -c '...'`, and a command a runbook shows is held to its profile either way. So a
            # command in a comment or in a quoted text that no shell runs is judged as well. One place is left out:
            # directly behind `=` or `,` the word ends an argument's value, as in `Values=aws platform`, and starts
            # none. A code span that holds the word alone names the tool. The rule reads the letters `aws`: a name of
            # the tool that the shell puts together, as `'aws'`, `a''ws` or `$AWS`, is not seen.
            start = r"(?<![=,])\baws(?:[ \t]"
            return [found.split() for found in re.findall(
                start + r"+|$)((?:(?!" + start + r"|$))[^\n`])*)", text.replace("\\\n", ""), re.M)]

        def opens_with_its_profile(words):
            service, call = (words + ["", ""])[:2]
            return (service in profiles and re.fullmatch(r"[a-z][a-z0-9-]*", call) is not None
                    and words[2:4] == profiles[service].split())

        def unprofiled(text):
            # A command opens with four words: a service of `profiles`, a subcommand of lowercase letters, digits and
            # hyphens, and the two words of that service's profile. Every other form is returned: a flag ahead of the
            # service or of the subcommand, another service, and a profile that is absent, comes later or is written
            # another way, a separator or a closing quote joined to one of the four words included.
            return [" ".join(["aws", *words]) for words in commands(text) if not opens_with_its_profile(words)]

        texts = {path.name: path.read_text(encoding="utf-8") for path in sorted((ROOT / rd.RUNBOOKS).glob("*.md"))}
        self.assertEqual([words[1] for words in commands(texts["RB-orphan-cleanup.md"])], ["describe-volumes", "scan"])
        self.assertEqual({name: found for name, text in texts.items() if (found := unprofiled(text))}, {})
        for text, found in (
                ("(`crates/kestrike-aws/src/ec2/pages.rs`): `aws ec2 describe-volumes --profile {ec2_read_profile}"
                 " --region {region}`\n```\naws dynamodb scan \\\n  --profile {store_read_profile} \\\n"
                 "  --table-name {store_table}\n```\n", []),
                ("`aws  ec2\tdescribe-volumes  --profile\t{ec2_read_profile}`", []),
                ("run `aws ec2 describe-volumes` first", ["aws ec2 describe-volumes"]),
                ("`aws\tec2 describe-volumes`", ["aws ec2 describe-volumes"]),
                ("`aws --region {region} ec2 describe-volumes --profile {ec2_read_profile}`",
                 ["aws --region {region} ec2 describe-volumes --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes --profile={ec2_read_profile}`",
                 ["aws ec2 describe-volumes --profile={ec2_read_profile}"]),
                ("`aws ec2 describe-volumes -r x`", ["aws ec2 describe-volumes -r x"]),
                ("aws ec2 describe-volumes \\\n  --region {region} --profile {ec2_read_profile}\n",
                 ["aws ec2 describe-volumes --region {region} --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-instance-status --include-all-instances`",
                 ["aws ec2 describe-instance-status --include-all-instances"]),
                ("`aws sts get-caller-identity`", ["aws sts get-caller-identity"]),
                ("`aws ec2 --no-verify-ssl --profile {ec2_read_profile} describe-volumes`",
                 ["aws ec2 --no-verify-ssl --profile {ec2_read_profile} describe-volumes"]),
                ("`aws dynamodb scan --profile {ec2_read_profile} --table-name {store_table}`",
                 ["aws dynamodb scan --profile {ec2_read_profile} --table-name {store_table}"]),
                ("`aws ec2 describe-instance-status --include-all-instances --profile {ec2_read_profile}`",
                 ["aws ec2 describe-instance-status --include-all-instances --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} && aws dynamodb scan`", ["aws dynamodb scan"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --region {region} && aws dynamodb scan"
                 " --profile {store_read_profile} --table-name {store_table}`", []),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} | aws dynamodb scan --profile"
                 " {ec2_read_profile}`", ["aws dynamodb scan --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes && aws dynamodb scan --profile {store_read_profile}`",
                 ["aws ec2 describe-volumes &&"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile}; aws dynamodb scan`",
                 ["aws ec2 describe-volumes --profile {ec2_read_profile};", "aws dynamodb scan"]),
                ("aws ec2 describe-volumes --profile {ec2_read_profile} && \\\n  aws dynamodb scan\n",
                 ["aws dynamodb scan"]),
                ("```\naws\nec2 describe-volumes --profile {ec2_read_profile}\n```\n", ["aws"]),
                ("aws \t\ndynamodb scan --profile {store_read_profile}\n", ["aws"]),
                ("aws ec2 describe-volumes --profile {ec2_read_profile} && aws", ["aws"]),
                ("the `aws` tool takes `--profile {ec2_read_profile}`", []),
                ("`aws dynamodb scan; --profile {store_read_profile}`",
                 ["aws dynamodb scan; --profile {store_read_profile}"]),
                ("`aws ec2 describe-volumes& --profile {ec2_read_profile}`",
                 ["aws ec2 describe-volumes& --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes| --profile {ec2_read_profile}`",
                 ["aws ec2 describe-volumes| --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes) --profile {ec2_read_profile}`",
                 ["aws ec2 describe-volumes) --profile {ec2_read_profile}"]),
                ("`aws ec2 Describe-Volumes --profile {ec2_read_profile}`",
                 ["aws ec2 Describe-Volumes --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-ipv6-pools --profile {ec2_read_profile}`", []),
                ("```\naw\\\ns ec2 describe-volumes\n```\n", ["aws ec2 describe-volumes"]),
                ("aws ec2 describe-volumes\\\n--profile {ec2_read_profile}\n",
                 ["aws ec2 describe-volumes--profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --filters"
                 " 'Name=tag:team,Values=aws platform'`", []),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} | jq '.x | select(.y == \"aws z\")'`",
                 ["aws z\")'"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} # then aws dynamodb scan`",
                 ["aws dynamodb scan"]),
                ("`aws ec2 describe-images --profile {ec2_read_profile} --owners aws`", []),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} > out.json 2>&1 && aws dynamodb scan`",
                 ["aws dynamodb scan"]),
                ("`sudo aws ec2 describe-volumes`", ["aws ec2 describe-volumes"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --filters Name=a,Values=it's`", []),
                ("`aws dynamodb scan --profile {store_read_profile} --segment 0#1 && aws ec2 describe-volumes`",
                 ["aws ec2 describe-volumes"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --filters '' aws`", []),
                ("`aws ec2 describe_volumes --profile {ec2_read_profile}`",
                 ["aws ec2 describe_volumes --profile {ec2_read_profile}"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} && sudo aws dynamodb scan`",
                 ["aws dynamodb scan"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --volume-ids $(aws dynamodb scan)`",
                 ["aws dynamodb scan)"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --volume-ids"
                 " \"$(aws dynamodb scan --table-name {store_table})\"`",
                 ["aws dynamodb scan --table-name {store_table})\""]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile}; sh -c 'aws dynamodb scan --table-name"
                 " {store_table}'`",
                 ["aws ec2 describe-volumes --profile {ec2_read_profile}; sh -c '",
                  "aws dynamodb scan --table-name {store_table}'"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} | ssh {host} 'aws dynamodb scan'`",
                 ["aws dynamodb scan'"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} && eval \"aws dynamodb scan\"`",
                 ["aws dynamodb scan\""]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} && /usr/local/bin/aws dynamodb scan`",
                 ["aws dynamodb scan"]),
                ("`ids=\"$(aws dynamodb scan --table-name {store_table})\"`",
                 ["aws dynamodb scan --table-name {store_table})\""]),
                ("`ids=\"$(aws ec2 describe-volumes --profile {ec2_read_profile} --region {region})\"`", []),
                ("`sh -c 'aws dynamodb scan --profile {store_read_profile} --table-name {store_table}'`", []),
                ("`echo 'aws ec2 describe-volumes'`", ["aws ec2 describe-volumes'"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --filters"
                 " Name=owner-alias,Values=self,aws other`", []),
                ("`aws ec2 describe-images --profile {ec2_read_profile} --owner-alias=aws --region {region}`", []),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} --filters 'Name=description,Values=x'"
                 " --note 'aws platform team'`", ["aws platform team'"]),
                ("`aws ec2 describe-volumes --profile {ec2_read_profile} && 'aws' dynamodb scan`", []),
                ("`aws ec2 describe-volumes --filters Name=owner-alias,Values=aws self`",
                 ["aws ec2 describe-volumes --filters Name=owner-alias,Values=aws self"])):
            with self.subTest(text):
                self.assertEqual(unprofiled(text), found)

    def test_a_committed_bind_runbook_states_the_precondition_its_read_and_what_a_miss_costs(self):
        # The bind's in-use check can answer while a process holds the namespace, so the runbook has the operator
        # establish and show that none does; each sentence it takes from the code is pinned to that code below.
        name = "RB-bind-volume.md"
        text = " ".join((ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8").split())

        def part(title, end):
            return text.partition(title)[2].partition(end)[0]

        def field(number, title, end):
            return self.step(name, number).partition(f"**{title}:**")[2].partition(f"- **{end}:**")[0]

        read, bind = self.step(name, 2), self.step(name, 3)
        # Step 2 names the script as its read, so the scans the runbook describes are pinned in the script.
        script = " ".join((ROOT / "scripts/bind-holders.sh").read_text(encoding="utf-8").split())
        for where, marks in (
                (self.row(name, "Entry conditions"),
                 ("every service that opens the volume's namespace on that host is stopped and stays stopped until "
                  "step 3 returns",)),
                (self.row(name, "Highest effect and overlays"),
                 ("IRREVERSIBLE (step 3,",
                  "where a process that holds the namespace open stores to it through a mapping while the tool's "
                  "count sets the block size: the kernel can drop that store with no error")),
                (self.row(name, "Global abort"), ("Step 2 prints a line behind its two headings.",)),
                (self.row(name, "Verification"), ("printed no line behind its two headings",)),
                (part("## The precondition", "## What the code does"),
                 ("Ahead of a bind, 0 processes hold the volume's namespace open.",
                  "The tool's own check is a second guard and no proof",
                  "That count judges one instant: a process that opens the namespace afresh in the tool's last "
                  "calls is not counted.",
                  "It does not read the namespace's two character devices, and a set of the block size by another "
                  "process in that instant hides an open file from it.",
                  "Nor is the count free for a holder it finds: its set of the block size can drop a store that "
                  "holder makes meanwhile")),
                (part("## What the code does", "## What a miss costs"),
                 ("each by its device number", "counts by the last part of its name",
                  "It does not keep out a plain open.",
                  "the tool holds an exclusive open of the namespace, but for one instant: the count, below, closes "
                  "the check's open and takes the exclusive open again",
                  "In the instant between the two, nothing keeps out a mount, a swap area or an exclusive open.",
                  "the kernel refuses the tool's second exclusive open, and the tool answers "
                  "`Identity(InUse(...))` and writes no driver attribute",
                  "It holds no open of the device then and sets no size again",
                  "One that came and ended inside the instant is the open afresh that the count does not judge",
                  "the tool has the kernel count the namespace's open files",
                  "sets the device's soft block size at an open that finds that count at 0, and at no other open",
                  "(512 bytes on a volume of 512-byte blocks)",
                  "The size a first open sets shows that no open file stood at that open, unless a process opened "
                  "the namespace afresh, or another process set that size, in the instant between the two "
                  "exclusive opens",
                  "Behind a count that read the size a first open sets the tool syncs the device",
                  "reads that size back through a second open, closes both, takes the exclusive open again and "
                  "reads the size",
                  "refuses with `Identity(OpenFile(...))` and writes no driver attribute",
                  "among a ring's registered files, in a socket's queue or in a mapping",
                  "The set of the size takes `CAP_SYS_ADMIN`",
                  "A process that holds the namespace open through a set can lose a store to it",
                  "the tool syncs the device, and then writes `vfio-pci`",
                  "Nothing between the count's last open and that write reads a process or the count again.",
                  "a process that opens the namespace afresh behind the tool's close of its first exclusive open",
                  "which are no open files of the block device",
                  "an open file that stood throughout, where another process sets the device's block size in the "
                  "instant between the tool's two exclusive opens to the size a first open sets",
                  "Where what the holder holds is one of the two character devices, the count refuses none of "
                  "them.",
                  "Where it is an open file of the block device or of a partition, the count refuses each of them "
                  "but the first while the holder's open file stands at the count's last open, unless another "
                  "process set the block size in the instant between the two exclusive opens:",
                  "behind the check's last read of its table", "later than 100 ms after it copied the table",
                  "no task holds the ring as a descriptor", "the check reads no mapping",
                  "in flight between two processes over a socket")),
                (part("## What a miss costs", "### Step 1:"),
                 ("the check answered, and the count did not judge that holder",
                  "or it holds one of the two character devices, which the count does not read, or another process "
                  "set the block size in the count's instant between its two exclusive opens",
                  "For a process that holds one of the two character devices the last point holds as well.",
                  "every buffered write that had returned success and that the kernel had not yet written to the "
                  "volume is dropped", "The `write` reported no error.",
                  "every later write through the descriptor fails",
                  "passes to the process that drives the controller through `vfio-pci`",
                  "This is by a reading of the kernel's source", "No run on a controller has shown it")),
                (part("## What the count costs a holder", "## What has been run"),
                 ("At each set that changes the block size the kernel first writes the device's dirty pages back "
                  "and then drops every page of the device's page cache.",
                  "once more where it then refuses with a descriptor of the device in hand, as it does for "
                  "`Identity(OpenFile(...))`",
                  "a store through a shared mapping that lands behind the write-back of its page and ahead of "
                  "that page's drop is dropped with the page",
                  "a later `msync` or `fsync` returns no error",
                  "a buffered `write` is kept on Linux v6.18",
                  "A kernel before v6.15 takes that lock in neither",
                  "whether the tool then refuses or, where that holder closed before the count's last open, binds",
                  "This is by a reading of the kernel's source",
                  "No stable branch was read for a backport of that lock.",
                  "No run has shown a dropped store.")),
                (part("## What has been run", "### Step 1:"),
                 ("No bind has been made by this runbook", "0 runs on a controller.",
                  "What the count costs a holder: a reading of the kernel's source, as that section says. 0 runs",
                  "ran as root on one loop device of 64 MiB with 512-byte blocks and one partition",
                  "31 steps, each with its expected line written ahead of it, 31 as expected.",
                  "it refused with `OpenFile` and left the size as found",
                  "behind the ring's holder at the third try",
                  "it left 512 bytes on the device while that file stood",
                  "0 runs of the count on an NVMe namespace, on a device of 4,096-byte blocks or ahead of a "
                  "controller's move.",
                  "one run of the walk a bind makes ahead of the driver move, over a fixture file",
                  "held the file by a shared mapping and no descriptor the walk answered that no process holds it",
                  "0 cases ran on a block device.",
                  "as an unprivileged user, against three scratch holders of `/dev/zero`",
                  "The read ran 0 times as root",
                  "No read has shown a holder of an NVMe namespace, or shown a namespace that no process holds.",
                  "The script of step 2, `scripts/bind-holders.sh`, whose scans are those scans",
                  "No case opened a block device.", "It ran 0 times as root and 0 times ahead of a bind.",
                  "no run shows which error lines, if any, a read as root prints on a host at rest")),
                (field(2, "Effect", "Precondition"), ("READ-ONLY",)),
                (read.partition("```sh")[2].partition("```")[0],
                 ("sh scripts/bind-holders.sh \"$ctrl\"",)),
                (field(2, "Action", "Expected invariant"),
                 ("`scripts/bind-holders.sh` is the read.",
                  "refuses a controller that does not list exactly one namespace",
                  "The script exits 0 where it printed no line behind its two headings, 1 where it printed one, "
                  "and 2, with nothing read,")),
                (field(2, "Action", "Expected invariant"),
                 ("or where sysfs lists the namespace, a partition of it or one of the two character devices and "
                  "its device number could not be read.",)),
                (field(2, "Action", "Expected invariant"),
                 ("where it does not run as root, where `/proc/self/ns/pid` does not name the initial PID "
                  "namespace,",
                  "where `/proc/self/ns/user` does not name the initial user namespace, where the `CapEff` of "
                  "`/proc/self/status` lacks `CAP_SYS_PTRACE`,",
                  "it lists no entry for a process the caller may not trace",
                  "A holder that is not listed gives no error",
                  "`kestrike-bind` tests the same four and binds nothing where one fails.")),
                (self.row(name, "Required access"),
                 ("in the host's PID namespace and user namespace, with `CAP_SYS_PTRACE`",
                  "`CAP_SYS_ADMIN`, `{wc_manifest}`, `{bind_state_dir}` and each other owner's `{other_state_dir}` "
                  "(step 3)")),
                (field(2, "Deviation", "Retry or reconcile"),
                 ("`must run in the host's user namespace` or `must hold CAP_SYS_PTRACE`, take the required access",
                  "Do not bind on an exit 2.")),
                (part("## What has been run", "### Step 1:"),
                 ("The cases answer the script's reads of its access themselves",
                  "for another user namespace and for a root without `CAP_SYS_PTRACE`.",
                  "As it stands it ran once for that namespace as that user and exited 2 with `must run as root`.")),
                (script,
                 ("[ \"$(id -u)\" = 0 ] || refuse \"must run as root\"",
                  f"[ \"$(readlink /proc/self/ns/pid)\" = 'pid:[{0xEFFF_FFFC}]' ] || refuse \"must run in the "
                  "host's PID namespace\"",
                  f"[ \"$(readlink /proc/self/ns/user)\" = 'user:[{0xEFFF_FFFD}]' ] || refuse \"must run in the "
                  "host's user namespace\"",
                  "caps=$(sed -n 's/^CapEff:[[:space:]]*//p' /proc/self/status)",
                  "[ $(( (0x$caps >> 19) & 1 )) -eq 1 ] || refuse \"must hold CAP_SYS_PTRACE\"")),
                (field(2, "Expected invariant", "Timeout"), ("The script exits 0.",)),
                (field(2, "Deviation", "Retry or reconcile"), ("Exit 2: the script read nothing",)),
                (field(3, "Precondition", "Target proof"), ("printed no line behind its two headings and exited 0",)),
                (field(2, "Expected invariant", "Timeout"),
                 ("no line behind the two headings: 0 processes hold the namespace open",)),
                (field(2, "Deviation", "Retry or reconcile"),
                 ("Do not bind.", "Stop that process by the procedure of the service it belongs to",
                  "or wait for it to end", "then run this step again from its start")),
                (script,
                 ("find /proc -maxdepth 5 -name net -prune -o -path '/proc/[0-9]*/task/[0-9]*/fd/*' -print0",
                  "find /proc -maxdepth 3 -name net -prune -o -path '/proc/[0-9]*/map_files/*' -print0",
                  "find /proc -maxdepth 4 -name net -prune -o -path '/proc/[0-9]*/task/[0-9]*/maps' -print |",
                  "find /proc -maxdepth 5 -name net -prune -o -path '/proc/[0-9]*/task/[0-9]*/fd/*' \\ "
                  "-lname 'anon_inode:\\[io_uring\\]' -print |")),
                (field(2, "Action", "Expected invariant"),
                 ("No scan opens a directory named `net`",
                  "Behind those it prints one line for each error of a scan",
                  "It leaves out the two errors that a process which ended during the read produces under its own "
                  "`/proc/PID`: no such file or directory, and no such process.")),
                (field(2, "Deviation", "Retry or reconcile"),
                 ("a line: a holder stands, or a scan could not read.",
                  "a process the read could not see into is not shown to hold nothing",
                  "where the line stays, escalate to `{escalation_owner}` with the read's output")),
                (script,
                 ("-path '/proc/[0-9]*/task/[0-9]*/fd/*' -print0", "-path '/proc/[0-9]*/map_files/*' -print0",
                  "stat -L -c '%F %t:%T %n'", "-path '/proc/[0-9]*/task/[0-9]*/maps'",
                  "-lname 'anon_inode:\\[io_uring\\]'", "s,/fd/,/fdinfo/,")),
                (script,
                 ("errors=$( export LC_ALL=C", "xargs -0 -r stat -L -c '%F %t:%T %n' | grep -F \"$want\"",
                  "} 2>&1 >&3 | grep -v -E \"/proc/[0-9]+.*: No such (file or directory|process)\\$\" ); } 3>&1",
                  "[ -z \"$errors\" ] || printf '%s\\n' \"$errors\"",
                  "grep -H -E \"^ *[0-9]+: (.*/)?($names)(\\\\\\\\040\\\\(deleted\\\\))?\\$\"")),
                (read.partition("What the read does not see:")[2],
                 ("a process that opens the namespace after the read", "a task the host is still starting",
                  "a ring that no task holds as a descriptor", "a descriptor in flight between two processes")),
                (field(3, "Effect", "Precondition"),
                 ("IRREVERSIBLE where a process holds the namespace open and the tool's check and its count both "
                  "miss it",
                  "and where a process that holds the namespace open stores to it through a mapping while the "
                  "tool's count sets the block size; otherwise REVERSIBLE by a release")),
                (field(3, "Precondition", "Target proof"),
                 ("step 2, made by the operator who binds, right before this step, printed no line",)),
                (field(3, "Precondition", "Target proof"), ("printed no line behind its two headings",)),
                (field(3, "Action", "Expected invariant"),
                 ("`kestrike-bind --wc-manifest {wc_manifest} --volume {volume_id} --state-dir {bind_state_dir}`",)),
                (field(3, "Action", "Expected invariant"),
                 ("`--other-state-dir {other_state_dir}` once for each other owner's state directory on "
                  "`{bind_host}`",
                  "`--allow-no-iommu` where `{bind_host}` is on the no-IOMMU allowlist `{no_iommu_allowlist}`",
                  "a controller that owner's mappings file records no longer refuses with `OtherOwner`",
                  "refuses with `Posture` unless `/sys/module/vfio/parameters/enable_unsafe_noiommu_mode` reads `Y` "
                  "and the command carries `--allow-no-iommu`",
                  "on a host with a guest IOMMU it refuses with `Posture` while that parameter reads `Y`")),
                (bind.partition("**Rollback or roll-forward:**")[2],
                 ("`--other-state-dir {other_state_dir}` for each other owner as in the bind",)),
                (field(3, "Deviation", "Retry or reconcile"),
                 ("`Identity(InUse(...))`: the tool found a use, in its check or at the count's second exclusive "
                  "open, and left the controller on `nvme`", "`Identity(Unverifiable(\"processes\"))`",
                  "`Identity(OpenFile(...))`: the kernel counted an open file of the namespace or of one of its "
                  "partitions at the tool's last open",
                  "no driver attribute was written, the tool's record is removed and the device has the block "
                  "size the tool found",
                  "The refusal is not without effect on that holder: the tool set the block size twice, and a "
                  "store the holder made through a mapping meanwhile can be lost with no error",
                  "have the data of each holder it names checked by the procedure of the service that holder "
                  "belongs to before the service uses the volume again",
                  "or a file the kernel has yet to release behind a process that ended a moment ago, as it "
                  "releases a ring's registered files",
                  "`Identity(Unverifiable(\"canary\"))`: the kernel refused the tool's set of the block size, as "
                  "it does without `CAP_SYS_ADMIN`")),
                (bind.partition("**Rollback or roll-forward:**")[2],
                 ("`kestrike-bind --release --state-dir {bind_state_dir}`",
                  "It returns nothing that a process lost to a miss.",
                  "Nor does it return a store that the count's set of the block size dropped."))):
            for mark in marks:
                with self.subTest("the runbook's text", mark=mark):
                    self.assertIn(mark, where)
        source = ROOT / "crates/kestrike/src"
        code = {path: " ".join((source / path).read_text(encoding="utf-8").split())
                for path in ("bind/binder.rs", "bind/count.rs", "bind/identity.rs", "bind/walk.rs", "bind/rings.rs",
                             "bind/host.rs", "bin/kestrike-bind.rs")}
        for path, pinned in (
                ("bind/binder.rs", "self.preflight(volume, request.posture, true) })?; if again != controller || "
                                   "state != original { return Err(BindError::Changed); } self.host "
                                   ".check_wc_loaded(request.wc) .map_err(BindError::Wc)?;"),
                ("bind/binder.rs", "let claim = recount(&self.kernel, &node, &controller.namespace, claim) "
                                   ".map_err(BindError::Identity)?; moved.push(controller.bdf.clone()); "
                                   "self.move_to_vfio(&controller.bdf, KERNEL_DRIVER, Some(claim))?;"),
                ("bind/binder.rs", "Self::Identity(IdentityError::OpenFile(namespace)) => write!( f, \"{self:?}: "
                                   "the kernel counts an open file of {namespace} or of one of its \\ partitions "
                                   "that the check's readings did not show\" ),"),
                ("bind/count.rs", "let canary = if first > logical { logical } else { canary }; kernel "
                                  ".set_block_size(&claim, canary) .map_err(unverifiable(\"canary\"))?;"),
                ("bind/count.rs", "match kernel.block_size(&control) { Ok(size) if size == canary => Ok(()), _ => "
                                  "Err(IdentityError::Unverifiable(\"control\")), }"),
                ("bind/count.rs", "drop(claim); let claim = kernel .open_device(node, true) .map_err(|_| "
                                  "IdentityError::InUse(namespace.to_owned()))?;"),
                ("bind/count.rs", "Ok(size) if size == first => {} Ok(size) if size == canary => { return "
                                  "Err(restored( &claim, IdentityError::OpenFile(namespace.to_owned()), )); }"),
                ("bind/count.rs", "kernel.sync_device(&claim).map_err(unverifiable(\"sync\"))?; Ok(claim)"),
                ("bind/count.rs", "while size < page && bytes & u64::from(size) == 0 { size <<= 1; }"),
                ("bind/count.rs", "let restored = |device: &File, refusal| { let _ = kernel.set_block_size(device, "
                                  "as_found); refusal };"),
                ("bind/count.rs", "if let Err(refusal) = control() { return Err(restored(&claim, refusal)); }"),
                ("bind/identity.rs", "OpenFile(String),"),
                ("bind/binder.rs", "VFIO, )?; self.write(\"unbind\", bdf, self.host.unbind_file(driver), bdf)?; "
                                   "drop(claim); self.write(\"bind\", bdf, self.host.bind_file(VFIO), bdf)?;"),
                ("bind/binder.rs", "other => write!(f, \"{other:?}\"),"),
                ("bind/binder.rs", "checkpoint::step(\"consultRecords\", \"\", || { self.check_unrecorded(&bdfs, "
                                   "request.others) })?;"),
                ("bind/binder.rs", "checkpoint::step(\"releaseConsult\", \"\", || { self.check_unrecorded(&bdfs, "
                                   "others) })?;"),
                ("bind/binder.rs", "fn check_unrecorded(&self, bdfs: &[&str], others: &[PathBuf]) -> Result<(), "
                                   "BindError> { let own = fs::metadata(&self.state_dir).ok(); for state_dir in "
                                   "others {"),
                ("bind/binder.rs", "let consistent = if guest_iommu { !no_iommu } else { no_iommu && "
                                   "posture.allow_no_iommu };"),
                ("bind/binder.rs", "let parameter = sys.join(\"module/vfio/parameters/enable_unsafe_noiommu_mode\");"),
                ("bind/binder.rs", "Ok(value) => value.trim() == \"Y\", Err(error) if error.kind() == "
                                   "io::ErrorKind::NotFound => false, Err(_) => return Err(BindError::Posture), };"),
                ("bind/binder.rs", "if !shown(&driver).is_ok_and(Path::is_dir) || !consistent { return "
                                   "Err(BindError::Posture); }"),
                ("bind/identity.rs", ".opened_through( |node| nodes.contains(&node) || characters.contains(&node), "
                                     "closing, )"),
                ("bind/identity.rs", "devices.iter().any(|device| device == name) || "
                                     "(characters_named.as_ref()).is_some_and(|(controller, generic)| { controller "
                                     "== name || generic == name })"),
                ("bind/identity.rs", ".custom_flags(libc::O_EXCL | libc::O_NONBLOCK)"),
                ("bind/identity.rs", "let serial = serial_of(volume).ok_or(IdentityError::VolumeId)?;"),
                ("bind/identity.rs", "InUse(String),"),
                ("bind/identity.rs", "Unverifiable(&'static str),"),
                ("bind/walk.rs", "pub(super) const ENTRY: Duration = Duration::from_millis(100);"),
                ("bind/walk.rs", "Some(Self::Device { block: kind == libc::S_IFBLK, major: found.stx_rdev_major, "
                                 "minor: found.stx_rdev_minor, })"),
                ("bind/rings.rs", "const RING: &str = \"anon_inode:[io_uring]\";"),
                ("bind/rings.rs", "const DELETED: &str = \"\\\\040(deleted)\";"),
                ("bind/rings.rs", "Some(name.strip_suffix(DELETED).unwrap_or(name))"),
                ("bin/kestrike-bind.rs", "\"--other-state-dir\" => value().map(|v| "
                                            "others.push(PathBuf::from(v))),"),
                ("bin/kestrike-bind.rs", "\"--allow-no-iommu\" =>"),
                ("bin/kestrike-bind.rs", "Action::Release => binder.release(&others).map(|()| "
                                            "println!(\"released\")),"),
                ("bin/kestrike-bind.rs", "\"--wc-manifest\" =>"), ("bin/kestrike-bind.rs", "\"--volume\" =>"),
                ("bin/kestrike-bind.rs", "\"--state-dir\" =>"), ("bin/kestrike-bind.rs", "\"--release\" =>"),
                ("bin/kestrike-bind.rs", "eprintln!(\"kestrike-bind: must run in the host's PID namespace\");"),
                ("bin/kestrike-bind.rs", "if unsafe { libc::geteuid() } != 0 { eprintln!(\"kestrike-bind: "
                                            "must run as root\");"),
                ("bind/host.rs", "const PROC_PID_INIT_INO: u64 = 0xEFFF_FFFC; "
                                 "Ok(fs::metadata(self.proc.join(\"self/ns/pid\"))?.ino() == PROC_PID_INIT_INO)"),
                ("bind/walk.rs", "const CAP_SYS_PTRACE: u32 = 19;"),
                ("bind/walk.rs", "const PROC_USER_INIT_INO: u64 = 0xEFFF_FFFD; let initial = "
                                 "fs::metadata(proc.join(\"self/ns/user\")).is_ok_and(|meta| meta.ino() == "
                                 "PROC_USER_INIT_INO);"),
                ("bind/walk.rs", ".is_some_and(|set| set & (1 << CAP_SYS_PTRACE) != 0)"),
                ("bind/walk.rs", "if !traces_every_process(&self.proc) { return None; }"),
                ("bin/kestrike-bind.rs", ".map(|mappings| println!(\"bound {mappings:?}\"))")):
            with self.subTest("the code the sentences are written from", path=path, code=pinned):
                self.assertEqual(code[path].count(pinned), 1)
        for path in ("bind/identity.rs", "bind/walk.rs", "bind/rings.rs"):
            with self.subTest("the check reads no memory mapping", path=path):
                self.assertNotIn("map_files", code[path])
                self.assertNotIn("/maps", code[path])
                self.assertNotIn("\"maps\"", code[path])

    def test_a_committed_bind_runbook_s_ring_scan_prints_the_unlinked_file_a_ring_holds_registered(self):
        # No line of step 2's read stands for no holder, so a holder's line the read fails to print is a miss. The
        # ring scan's own command runs here over a ring's listing: the kernel prints an unlinked file's name with
        # an escaped ` (deleted)` behind it, and the tool strips that suffix before it compares the name.
        block = (ROOT / "scripts/bind-holders.sh").read_text(encoding="utf-8")
        scans = re.findall(r'xargs -r (grep -H -E "\^ \*\[0-9\]\+: [^\n]*")\n', block)
        self.assertEqual(len(scans), 1, block)
        slots = ("/dev/nvme7n1", "/dev/nvme7n1\\040(deleted)", "ng7n1", "/tmp/nvme7n1p2\\040(deleted)",
                 "/dev/nvme7n10", "/dev/nvme7n1\\040(deleted)x", "/dev/xnvme7", "<none>")
        with tempfile.TemporaryDirectory() as temp:
            listing = Path(temp) / "fdinfo"
            listing.write_text("UserFiles:\t8\n" + "".join(f"{slot:5}: {name}\n" for slot, name in enumerate(slots))
                               + "UserBufs:\t0\n", encoding="utf-8")
            done = subprocess.run(["sh", "-c", f'names="nvme7n1|nvme7n1p2|nvme7|ng7n1"; {scans[0]} "$1"', "sh",
                                   str(listing)], capture_output=True, text=True, check=False,
                                  env={**os.environ, "LC_ALL": "C"})
        self.assertEqual(done.stderr, "")
        self.assertEqual([line.rpartition(": ")[2] for line in done.stdout.splitlines()], list(slots[:4]))

    @unittest.skipUnless(sys.platform.startswith("linux"), "the read's scans are GNU programs over a proc tree")
    def test_a_committed_bind_runbook_s_read_prints_the_error_of_a_scan_that_could_not_read(self):
        # No line of step 2's read stands for no holder, so a scan that could not read a process must print a line
        # too. The read's own scans run here over a tree shaped as proc: task 100's `maps` cannot be read, task 200
        # holds the wanted file by descriptor and maps a wanted name, and its descriptor 5 is on a file that is
        # gone, as an ended process leaves it; task 300 holds a ring with an unlinked file registered. Each `net`
        # directory refuses its listing, as the kernel does for a process that ended and is not reaped: no scan
        # reads one, so none may open one.
        block = (ROOT / "scripts/bind-holders.sh").read_text(encoding="utf-8")
        scans = block.partition("paste -s -d ';'\n")[2]
        self.assertIn("find /proc ", scans)
        with tempfile.TemporaryDirectory() as temp:
            proc, held = Path(temp) / "proc", Path(temp) / "held"
            held.write_text("held\n", encoding="utf-8")
            tasks = {}
            for pid in ("100", "200", "300"):
                tasks[pid] = proc / pid / "task" / pid
                (tasks[pid] / "fd").mkdir(parents=True)
                for net in (proc / pid / "net", tasks[pid] / "net"):
                    net.mkdir(mode=0)
            (tasks["100"] / "maps").mkdir()
            (tasks["200"] / "fd" / "4").symlink_to(held)
            (tasks["200"] / "fd" / "5").symlink_to(Path(temp) / "gone")
            mapping = "ffff8000-ffff9000 rw-s 00000000 103:00 12                    /dev/nvme7n1"
            other = "ffff9000-ffffa000 r--p 00000000 103:02 7 /usr/lib/libc.so.6"
            (tasks["200"] / "maps").write_text(f"{mapping}\n{other}\n", encoding="utf-8")
            (tasks["300"] / "maps").write_text("", encoding="utf-8")
            (tasks["300"] / "fd" / "3").symlink_to("anon_inode:[io_uring]")
            (tasks["300"] / "fdinfo").mkdir()
            slot = "    0: /dev/nvme7n1\\040(deleted)"
            (tasks["300"] / "fdinfo" / "3").write_text(f"UserFiles:\t1\n{slot}\nUserBufs:\t0\n", encoding="utf-8")
            done = subprocess.run(["sh", "-c", scans.replace("/proc", str(proc))], capture_output=True, text=True,
                                  check=False, env={**os.environ, "want": f"regular file 0:0 {proc}",
                                                    "names": "nvme7n1|nvme7"})
            for net in proc.glob("**/net"):
                net.chmod(0o700)
            self.assertEqual(done.stderr, "")
            self.assertEqual(done.returncode, 1)
            self.assertEqual(done.stdout.splitlines(),
                             [f"regular file 0:0 {tasks['200']}/fd/4", f"{tasks['200']}/maps:{mapping}",
                              f"{tasks['300']}/fdinfo/3:{slot}", f"grep: {tasks['100']}/maps: Is a directory"])

    BIND_READ = ROOT / "scripts/bind-holders.sh"
    BIND_HEADINGS = ["looks for: nvme7n1|nvme7n1p1|nvme7|ng7n1",
                     "block special file 103:7;block special file 103:8;character special file {zero};"
                     "character special file {full}"]

    @staticmethod
    def device(path):
        """The device number of the node at `path` as `stat -c %t:%T` prints it, and as sysfs prints it."""
        number = os.stat(path).st_rdev
        return f"{os.major(number):x}:{os.minor(number):x}", f"{os.major(number)}:{os.minor(number)}\n"

    def bind_sys(self, root, namespaces=("nvme7n1",)):
        """A tree shaped as the sysfs of controller nvme7 with namespace nvme7n1 and its partition nvme7n1p1. The
        controller's character device carries the device number of `/dev/zero` and the namespace's character
        device that of `/dev/full`, so a descriptor on one of those two nodes is a descriptor on a device the read
        looks for; the block devices carry numbers no node of the test has."""
        controller, disk = root / "class/nvme/nvme7", root / "block/nvme7n1"
        for name in (*namespaces, "ng7n1"):
            (controller / name).mkdir(parents=True)
        (disk / "nvme7n1p1").mkdir(parents=True)
        for path, number in ((disk / "dev", "259:7\n"), (disk / "nvme7n1p1/dev", "259:8\n"),
                             (controller / "dev", self.device("/dev/zero")[1]),
                             (controller / "ng7n1/dev", self.device("/dev/full")[1])):
            path.write_text(number, encoding="utf-8")
        return [line.format(zero=self.device("/dev/zero")[0], full=self.device("/dev/full")[0])
                for line in self.BIND_HEADINGS]

    BIND_NAMESPACE = "pid:[4026531836]"
    BIND_USER_NAMESPACE = "user:[4026531837]"
    BIND_CAPABILITIES = "000001ffffffffff"

    def bind_read(self, sys_root, proc_root="/proc", arguments=("nvme7",), user="0", namespace=BIND_NAMESPACE,
                  user_namespace=BIND_USER_NAMESPACE, capabilities=BIND_CAPABILITIES, own=False):
        """Runs the read's script with every `/sys` of its text read as `sys_root` and every `/proc` as `proc_root`.
        The script takes no root as an input, so that no option or variable can turn a read for a bind away from
        the host; the test rewrites the two paths in the text it runs. The script refuses a caller that the host's
        `/proc` may not show every process, and takes no input for that either. The test answers `id -u` with
        `user` by a shell function ahead of the text, and has the script read a directory of the test's in place
        of `/proc/self`: its links `ns/pid` and `ns/user` read `namespace` and `user_namespace`, and its `status`
        carries `capabilities` as `CapEff`, each left out for `None`. The script's own `readlink` and `sed` read
        them. With `own` the script reads its access as it stands, `id` and `proc_root`'s `self`."""
        roots = {"sys": str(sys_root), "proc": str(proc_root)}
        text = self.BIND_READ.read_text(encoding="utf-8")
        with tempfile.TemporaryDirectory() as directory:
            access = Path(directory)
            if not own:
                (access / "ns").mkdir()
                for name, link in (("pid", namespace), ("user", user_namespace)):
                    if link is not None:
                        (access / "ns" / name).symlink_to(link)
                effective = "" if capabilities is None else f"CapEff:\t{capabilities}\n"
                (access / "status").write_text(f"Name:\tsh\nCapPrm:\t{self.BIND_CAPABILITIES}\n{effective}"
                                               f"CapBnd:\t{self.BIND_CAPABILITIES}\n", encoding="utf-8")
                text = f"id() {{ echo '{user}'; }}\n" + text.replace("/proc/self/", "\0/")
            text = re.sub(r"/(proc|sys)\b", lambda found: roots[found.group(1)], text).replace("\0", str(access))
            return subprocess.run(["sh", "-c", text, "bind-holders.sh", *arguments], capture_output=True, text=True,
                                  check=False)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the read's scans are GNU programs over a proc tree")
    def test_the_bind_read_exits_0_only_where_it_prints_no_line_behind_its_two_headings(self):
        # A caller refuses a bind on the read's exit status, so the status must follow the lines: 0 with none
        # behind the two headings, 1 with a holder's line or an error's. Each case is a tree shaped as proc, read in
        # place of the host's: process 100 holds near misses only (a node of another number, files whose names
        # start or end with a wanted name) and the case adds process 200. A tree shows the script's comparisons
        # and its status; it does not show what a kernel lists for the holder of a block device.
        zero = self.device("/dev/zero")[0]
        near = ("ffff6000-ffff7000 rw-s 00000000 103:09 12                    /dev/nvme7n10\n"
                "ffff7000-ffff8000 rw-s 00000000 103:0a 13                    /dev/xnvme7n1")
        unlinked = "ffff8000-ffff9000 rw-s 00000000 103:07 12                    /dev/nvme7n1 (deleted)"
        bare = "ffff8000-ffff9000 rw-s 00000000 00:05 12                     nvme7n1"
        mapping = "ffff8000-ffff9000 rw-s 00000000 103:08 12                    /dev/nvme7n1p1"
        slot = "    0: /dev/nvme7n1"

        def descriptor(task, temp):
            (task / "fd/4").symlink_to("/dev/zero")
            return [f"character special file {zero} {task}/fd/4"]

        def mapped_device(task, temp):
            (task.parents[1] / "map_files").mkdir()
            (task.parents[1] / "map_files/ffff8000-ffff9000").symlink_to("/dev/zero")
            return [f"character special file {zero} {task.parents[1]}/map_files/ffff8000-ffff9000"]

        def mapped_name(task, temp):
            (task / "maps").write_text(f"{near}\n{mapping}\n", encoding="utf-8")
            return [f"{task}/maps:{mapping}"]

        def mapped_unlinked(task, temp):
            (task / "maps").write_text(f"{near}\n{unlinked}\n", encoding="utf-8")
            return [f"{task}/maps:{unlinked}"]

        def mapped_bare(task, temp):
            (task / "maps").write_text(f"{near}\n{bare}\n", encoding="utf-8")
            return [f"{task}/maps:{bare}"]

        def ring(task, temp):
            (task / "fd/3").symlink_to("anon_inode:[io_uring]")
            (task / "fdinfo").mkdir()
            (task / "fdinfo/3").write_text(f"UserFiles:\t1\n{slot}\nUserBufs:\t0\n", encoding="utf-8")
            return [f"{task}/fdinfo/3:{slot}"]

        def unreadable(task, temp):
            (task / "maps").unlink()
            (task / "maps").mkdir()
            return [f"grep: {task}/maps: Is a directory"]

        def ended(task, temp):
            (task / "fd/5").symlink_to(temp / "gone")
            return []

        for name, holder in (("no holder", None), ("a descriptor", descriptor),
                             ("a mapping alone, by its device number", mapped_device),
                             ("a mapping alone, by its name", mapped_name),
                             ("a mapping alone, by the name of an unlinked file", mapped_unlinked),
                             ("a mapping alone, by a name with no directory", mapped_bare),
                             ("a ring's registered file", ring),
                             ("a scan that could not read", unreadable),
                             ("a descriptor whose process ended during the read", ended)):
            with self.subTest(name), tempfile.TemporaryDirectory() as directory:
                temp = Path(directory)
                headings = self.bind_sys(temp / "sys")
                (temp / "other").write_text("other\n", encoding="utf-8")
                for pid in ("100", "200"):
                    (temp / "proc" / pid / "task" / pid / "fd").mkdir(parents=True)
                    (temp / "proc" / pid / "task" / pid / "maps").write_text("", encoding="utf-8")
                idle = temp / "proc/100/task/100"
                (idle / "fd/3").symlink_to(temp / "other")
                (idle / "fd/4").symlink_to("/dev/null")
                (idle / "fd/6").symlink_to("anon_inode:[io_uring]")
                (idle / "maps").write_text(f"{near}\n", encoding="utf-8")
                (idle / "fdinfo").mkdir()
                (idle / "fdinfo/6").write_text("UserFiles:\t2\n    0: /dev/xnvme7n1\n    1: /dev/nvme7n10\n",
                                               encoding="utf-8")
                expected = holder(temp / "proc/200/task/200", temp) if holder else []
                done = self.bind_read(temp / "sys", temp / "proc")
                self.assertEqual(done.stderr, "")
                self.assertEqual(done.stdout.splitlines(), headings + expected)
                self.assertEqual(done.returncode, 1 if expected else 0)

    def test_the_bind_read_reads_nothing_for_a_name_that_is_no_controller_with_one_namespace(self):
        # The scans look for the names and numbers of one namespace. A name that resolves to none, or to more than
        # one, would have them look for nothing or for another device, and a read that then printed no line would
        # pass for a volume it never looked at: the script exits 2 ahead of its headings instead.
        for name, namespaces, arguments, reason in (
                ("the controller", ("nvme7n1",), ("nvme7",), None),
                ("the namespace", ("nvme7n1",), ("nvme7n1",), None),
                ("no argument", ("nvme7n1",), (), "usage: bind-holders.sh CONTROLLER|NAMESPACE"),
                ("two arguments", ("nvme7n1",), ("nvme7", "nvme7n1"), "usage: bind-holders.sh CONTROLLER|NAMESPACE"),
                ("a partition", ("nvme7n1",), ("nvme7n1p1",), "is no controller name"),
                ("a pattern", ("nvme7n1",), ("nvme7|x",), "is no controller name"),
                ("two names in one argument", ("nvme7n1",), ("nvme7\nnvme7",), "is no controller name"),
                ("another controller", ("nvme7n1",), ("nvme8",), "class/nvme/nvme8 is no controller of this host"),
                ("a namespace the controller does not list", ("nvme7n1",), ("nvme7n2",),
                 "controller nvme7 lists namespace nvme7n1, not nvme7n2"),
                ("a controller with two namespaces", ("nvme7n1", "nvme7n2"), ("nvme7",),
                 "controller nvme7 lists 2 namespaces, not 1"),
                ("a namespace of a controller with two", ("nvme7n1", "nvme7n2"), ("nvme7n1",),
                 "controller nvme7 lists 2 namespaces, not 1"),
                ("a controller with no namespace", (), ("nvme7",), "controller nvme7 lists 0 namespaces, not 1")):
            with self.subTest(name), tempfile.TemporaryDirectory() as directory:
                temp = Path(directory)
                headings = self.bind_sys(temp / "sys", namespaces)
                (temp / "proc").mkdir()
                done = self.bind_read(temp / "sys", temp / "proc", arguments)
                if reason is None:
                    self.assertEqual((done.returncode, done.stdout.splitlines(), done.stderr), (0, headings, ""))
                else:
                    self.assertEqual((done.returncode, done.stdout), (2, ""))
                    self.assertEqual(len(done.stderr.splitlines()), 1, done.stderr)
                    self.assertTrue(done.stderr.startswith("bind-holders.sh: "), done.stderr)
                    self.assertIn(reason, done.stderr)
        with self.subTest("a namespace with no device number"), tempfile.TemporaryDirectory() as directory:
            temp = Path(directory)
            self.bind_sys(temp / "sys")
            (temp / "sys/block/nvme7n1/dev").unlink()
            (temp / "proc").mkdir()
            done = self.bind_read(temp / "sys", temp / "proc")
            self.assertEqual((done.returncode, done.stdout), (2, ""))
            self.assertIn("block/nvme7n1/dev cannot be read", done.stderr)
        with self.subTest("a controller with no device number"), tempfile.TemporaryDirectory() as directory:
            temp = Path(directory)
            self.bind_sys(temp / "sys")
            (temp / "sys/class/nvme/nvme7/dev").unlink()
            (temp / "proc").mkdir()
            done = self.bind_read(temp / "sys", temp / "proc")
            self.assertEqual((done.returncode, done.stdout), (2, ""))
            self.assertIn("class/nvme/nvme7/dev cannot be read", done.stderr)

    @unittest.skipUnless(sys.platform.startswith("linux"), "the read's scans are GNU programs over a proc tree")
    def test_the_bind_read_reads_nothing_as_another_user_than_root_or_in_another_pid_namespace(self):
        # The scans read the script's own view of the process table. In another PID namespace than the initial
        # one the kernel lists that namespace's processes alone, and on a `/proc` that hides processes it lists no
        # entry for one the caller may not trace: another user than root, a user of another user namespace and a
        # root without CAP_SYS_PTRACE may not. A holder that is not listed gives no error, so the read would print
        # no line and exit 0 beside it. The script exits 2 ahead of every read of sysfs instead, here on a tree
        # whose controller it would otherwise read, with process 200 holding the controller's node. The kernel
        # names the initial namespaces `pid:[4026531836]` and `user:[4026531837]`, the numbers `kestrike-bind`
        # compares, and CAP_SYS_PTRACE is bit 19 of `CapEff`.
        pid, user, traces = "must run in the host's PID namespace", "must run in the host's user namespace", \
            "must hold CAP_SYS_PTRACE"
        for name, access, reason in (
                ("root in the initial namespaces with every capability", {}, None),
                ("root with CAP_SYS_PTRACE alone", {"capabilities": "0000000000080000"}, None),
                ("another user", {"user": "1001"}, "must run as root"),
                ("another user in another PID namespace", {"user": "1001", "namespace": "pid:[4026532345]"},
                 "must run as root"),
                ("no user", {"user": ""}, "must run as root"),
                ("root in another PID namespace", {"namespace": "pid:[4026532345]"}, pid),
                ("root where the PID namespace cannot be read", {"namespace": None}, pid),
                ("root in another user namespace", {"user_namespace": "user:[4026532346]"}, user),
                ("root where the user namespace cannot be read", {"user_namespace": None}, user),
                ("root with every capability but CAP_SYS_PTRACE", {"capabilities": "000001fffff7ffff"}, traces),
                ("root with no capability", {"capabilities": "0000000000000000"}, traces),
                ("root where the capabilities cannot be read", {"capabilities": None}, traces),
                ("root where the capabilities are no number", {"capabilities": "80000; echo"}, traces)):
            with self.subTest(name), tempfile.TemporaryDirectory() as directory:
                temp = Path(directory)
                headings = self.bind_sys(temp / "sys")
                task = temp / "proc/200/task/200"
                (task / "fd").mkdir(parents=True)
                (task / "maps").write_text("", encoding="utf-8")
                (task / "fd/4").symlink_to("/dev/zero")
                done = self.bind_read(temp / "sys", temp / "proc", **access)
                if reason is None:
                    line = f"character special file {self.device('/dev/zero')[0]} {task}/fd/4"
                    self.assertEqual((done.returncode, done.stdout.splitlines(), done.stderr),
                                     (1, headings + [line], ""))
                else:
                    self.assertEqual((done.returncode, done.stdout, done.stderr),
                                     (2, "", f"bind-holders.sh: {reason}\n"))
        # The script's own reads, with none answered by the test: what this user is told. A tree stands in for
        # `/proc`, so for root the read of the PID namespace finds no link and refuses.
        with self.subTest("the script's own reads of its access"), tempfile.TemporaryDirectory() as directory:
            temp = Path(directory)
            self.bind_sys(temp / "sys")
            (temp / "proc").mkdir()
            done = self.bind_read(temp / "sys", temp / "proc", own=True)
            self.assertEqual((done.returncode, done.stdout), (2, ""))
            self.assertEqual(done.stderr.splitlines()[-1],
                             f"bind-holders.sh: {'must run as root' if os.geteuid() else pid}")

    @unittest.skipUnless(sys.platform.startswith("linux"), "the read's scans are GNU programs over a proc tree")
    def test_the_bind_read_reads_nothing_where_a_node_it_looks_for_has_no_device_number_it_could_read(self):
        # The scans of descriptors and of `map_files` compare device numbers. A partition or a character device
        # that sysfs lists while its `dev` cannot be read would be looked for by name alone, and a process that
        # holds it by a descriptor would print no line. Process 200 holds the node whose number the namespace's
        # character device carries: with that device's `dev` gone the read would exit 0 beside it, so the script
        # exits 2 ahead of its headings instead. A `dev` that is a directory cannot be read by root either.
        for name, node in (("the partition", "block/nvme7n1/nvme7n1p1"),
                           ("the namespace's character device", "class/nvme/nvme7/ng7n1")):
            for state in ("gone", "a directory"):
                with self.subTest(name, dev=state), tempfile.TemporaryDirectory() as directory:
                    temp = Path(directory)
                    self.bind_sys(temp / "sys")
                    (temp / "sys" / node / "dev").unlink()
                    if state == "a directory":
                        (temp / "sys" / node / "dev").mkdir()
                    task = temp / "proc/200/task/200"
                    (task / "fd").mkdir(parents=True)
                    (task / "maps").write_text("", encoding="utf-8")
                    (task / "fd/4").symlink_to("/dev/full")
                    done = self.bind_read(temp / "sys", temp / "proc")
                    self.assertEqual((done.returncode, done.stdout), (2, ""))
                    self.assertEqual(done.stderr, "bind-holders.sh: of the nodes nvme7n1|nvme7n1p1|nvme7|ng7n1, 3 "
                                                  "have a device number that could be read\n")

    BIND_HOLDERS = {
        "descriptor": "import os, time\nprint(os.open('/dev/zero', os.O_RDONLY), flush=True)\ntime.sleep(120)\n",
        "mapping": "import mmap, os, sys, time\nfile = os.open(sys.argv[1], os.O_RDWR)\n"
                   "held = mmap.mmap(file, 4096, mmap.MAP_SHARED)\nos.close(file)\nprint('mapped', flush=True)\n"
                   "time.sleep(120)\n",
        # io_uring_setup is system call 425 and io_uring_register 427 on every architecture; operation 2
        # registers files.
        "ring": "import ctypes, os, sys, time\nlibc = ctypes.CDLL(None, use_errno=True)\n"
                "libc.syscall.restype = ctypes.c_long\n"
                "ring = libc.syscall(425, 1, ctypes.create_string_buffer(120))\n"
                "file = os.open(sys.argv[1], os.O_RDONLY)\n"
                "if ring < 0 or libc.syscall(427, int(ring), 2, (ctypes.c_int * 1)(file), 1) < 0:\n"
                "    print('none', os.strerror(ctypes.get_errno()), flush=True)\n    sys.exit(0)\n"
                "os.close(file)\nprint(ring, flush=True)\ntime.sleep(120)\n"}

    @unittest.skipUnless(sys.platform.startswith("linux"), "the read's scans are GNU programs over a proc tree")
    def test_the_bind_read_prints_a_live_process_that_holds_by_descriptor_by_mapping_alone_and_by_a_ring(self):
        # The kernel's own listings, read from the host's /proc: one process holds `/dev/zero` by a descriptor
        # while the tree read as sysfs gives the controller that node's device number; one mapped a regular file
        # named as the namespace and closed its descriptor; one registered that file with a ring and closed its
        # descriptor, where the host allows a ring. The read prints each and exits 1. No block device is opened,
        # so this shows a holder of a character device by its number and holders of a regular file by its name,
        # not a holder of a namespace; and a run by a user other than root also prints the errors of what that
        # user may not read, so no case here shows a live read that exits 0.
        with tempfile.TemporaryDirectory() as directory:
            temp = Path(directory)
            headings = self.bind_sys(temp / "sys")
            # The kernel's `maps` line carries the mapped file's resolved path, and a temporary directory can be
            # named through a symbolic link.
            named = (temp / "nvme7n1").resolve()
            named.write_bytes(bytes(4096))
            started, said = {}, {}
            try:
                for kind, code in self.BIND_HOLDERS.items():
                    started[kind] = subprocess.Popen([sys.executable, "-c", code, str(named)],
                                                     stdout=subprocess.PIPE, text=True)
                    said[kind] = started[kind].stdout.readline().split()
                done = self.bind_read(temp / "sys")
            finally:
                for process in started.values():
                    process.kill()
                    process.wait()
                    process.stdout.close()
        lines = done.stdout.splitlines()
        self.assertEqual((lines[:2], done.stderr, done.returncode), (headings, "", 1))

        def held(kind):
            pid = started[kind].pid
            return [line for line in lines[2:] if f"/proc/{pid}/" in line
                    and not line.startswith(("find: ", "stat: ", "grep: ", "sed: ", "xargs: "))]

        pid = started["descriptor"].pid
        self.assertEqual(held("descriptor"), [f"character special file {self.device('/dev/zero')[0]} "
                                              f"/proc/{pid}/task/{pid}/fd/{said['descriptor'][0]}"])
        self.assertEqual(said["mapping"], ["mapped"])
        pid = started["mapping"].pid
        self.assertEqual(len(held("mapping")), 1, held("mapping"))
        self.assertRegex(held("mapping")[0], rf"^/proc/{pid}/task/{pid}/maps:[0-9a-f]+-[0-9a-f]+ rw-s .* {named}$")
        if said["ring"][0] == "none":
            self.skipTest(f"this host allows no ring: {' '.join(said['ring'][1:])}")
        pid = started["ring"].pid
        self.assertEqual(len(held("ring")), 1, held("ring"))
        self.assertRegex(held("ring")[0], rf"^/proc/{pid}/task/{pid}/fdinfo/{said['ring'][0]}: +0: (.*/)?nvme7n1$")

    def test_a_committed_abandon_proof_names_the_operation_released_and_reads_a_hibernated_host_as_running(self):
        proof = self.step("RB-wave.md", 7).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        self.assertIn("`Command::Abandon { id }`", self.step("RB-wave.md", 7))
        for mark in ("the retry's operation id", "terminated, or stopped with hibernation ruled out",
                     "HibernationOptions.Configured", "read any other answer as a running host",
                     "another owner, generation or attempt counter"):
            self.assertIn(mark, proof)
        self.assertNotIn("stopped or terminated", proof)

    def test_a_committed_wave_runbook_states_which_restarts_halt_the_gate_and_what_an_abandon_releases(self):
        text = " ".join((ROOT / rd.RUNBOOKS / "RB-wave.md").read_text(encoding="utf-8").split())
        code = text.partition("## What the code does")[2].partition("### Step 1:")[0]
        for mark in ("`Gate::watched`", "from its basic evidence to its full evidence", "`Gate::verified`",
                     "`Gate::color_done`", "An `Abandon` releases an unreleased action only"):
            self.assertIn(mark, code)
        resume = self.step("RB-wave.md", 6).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("an `Abandon` does not release it", resume)
        start = self.step("RB-wave.md", 2).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("`halted`", start)

    def test_a_committed_attach_slot_runbook_covers_an_ended_registrant_whose_entry_was_shed(self):
        find = self.step("RB-attach-slots.md", "K1")
        self.assertIn("`registrant-ended`", find.partition("**Precondition:**")[2].partition("- **Target proof:**")[0])
        shed = find.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("the record retains no entry", rd.TBD, "escalate to `{escalation_owner}`"):
            self.assertIn(mark, shed)

    def test_a_committed_blocker_runbook_blocks_the_read_of_a_suspecting_hosts_partition(self):
        # A host's partition is a field of the directory file alone, which the read role cannot read.
        escalate = self.step("RB-blocker.md", "N1").partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        proof = self.step("RB-blocker.md", "N2").partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark, text in ((rd.TBD, escalate.partition("partition")[2]), ("the partition was not read", escalate),
                           ("partition, whose read is blocked", proof)):
            with self.subTest(mark):
                self.assertIn(mark, text)

    def row(self, name, row):
        text = (ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8")
        found = re.search(rf"^\| {row} \| (.*) \|$", text, re.M)
        assert found is not None, (name, row)
        return found.group(1)

    def test_a_committed_control_plane_runbook_reads_an_accepted_report_where_the_loop_shows_it(self):
        compare, correct = self.step("RB-control-plane.md", "F1"), self.step("RB-control-plane.md", "F2")
        # The service prints a status line per tick and no line for a refused host report.
        with self.subTest("the journal line"):
            self.assertNotIn("the journal line", compare.partition("**Evidence:**")[2])
        invariant = correct.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        timeout = correct.partition("**Timeout:**")[2].partition("- **Deviation:**")[0]
        refused = self.row("RB-control-plane.md", "Verification").partition("A refused report (steps F1 and F2):")[2]
        # A key change drops the host's report state, so the host leaves the silent count and takes a live verdict
        # at its second accepted report. The plain status prints the verdict counts; the silent count and the
        # refused tag stand in the sealed status alone.
        for mark, text in (("two report periods", timeout), ("`zones.hosts.silent`", invariant), (rd.TBD, invariant),
                           ("`zones.hosts.silent`", refused), (rd.TBD, refused.partition("; or, where")[0]),
                           ("`complete.instances`", invariant), ("neither sealed field is read", invariant),
                           ("`complete.instances`", refused), ("neither sealed field was read", refused)):
            with self.subTest(mark=mark, text=text[:40]):
                self.assertIn(mark, text)
        # The counts name no host: the one reading that is this host's is every unretired host of the zone live,
        # on a tick that admitted the new directory version, and a delta of the counts proves nothing by itself.
        for mark, text in (("`live` under `verdicts` equals the number of", invariant),
                           ("`directory_version`", invariant), ("does not prove it", invariant),
                           ("states the acceptance as not read", invariant),
                           ("`live` under `verdicts` equals the number of", refused),
                           ("`directory_version`", refused), ("states the acceptance as not read", refused)):
            with self.subTest(mark=mark, text=text[:40]):
                self.assertIn(mark, text)

    def test_a_committed_control_plane_runbook_names_both_persons_of_each_two_person_step(self):
        # A step marked TWO-PERSON-REQUIRED names its requester and its approver in the evidence.
        name = "RB-control-plane.md"
        text = (ROOT / rd.RUNBOOKS / name).read_text(encoding="utf-8")
        guarded = []
        for number in re.findall(r"^### Step ([^:\n]+): ", text, re.M):
            step = self.step(name, number)
            if "TWO-PERSON-REQUIRED" in step.partition("**Effect:**")[2].partition("- **Precondition:**")[0]:
                guarded.append(number)
                with self.subTest(step=number):
                    self.assertIn("both persons", step.partition("**Evidence:**")[2])
        self.assertIn("F2", guarded)
        with self.subTest("the header's Evidence row"):
            self.assertIn("both persons of step F2", self.row(name, "Evidence"))

    def test_a_committed_hold_runbook_verifies_a_lone_loss_by_the_states_the_plan_can_show(self):
        name = "RB-correlated-hold.md"
        lone = self.row(name, "Verification").partition("A volume lost alone:")[2].partition(
            "An exhausted generation:")[0]
        # `Initial` stands only at `E = 0`, and step A1's Deviation tells a created volume from a missing one.
        for mark in ("`Initial`, the temporary state", "`Protected`", "`Replacing` at `Created`",
                     "`ReplacementExhausted`, which opens step X1", "which of the three"):
            with self.subTest(mark):
                self.assertIn(mark, lone)
        # The header rows name who decides the read-only steps A1 and X1 and what those steps keep.
        for row, mark in (("Decision authority", "a volume lost alone and an exhausted generation"),
                          ("Evidence", "the shard rows, the record read and the escalation record")):
            with self.subTest(row):
                self.assertIn(mark, self.row(name, row))

    def test_a_committed_hold_runbook_gives_each_row_after_a_lone_loss_an_outcome(self):
        name = "RB-correlated-hold.md"
        lone = self.row(name, "Verification").partition("A volume lost alone:")[2].partition(
            "An exhausted generation:")[0]
        # `assess` returns an impaired active volume's row and a retirement request ahead of its `E = 0` test, and a
        # receipt at `Issued` records no outcome of its create, so a volume can stand under the attempt's token.
        for mark in ("`VolumeImpaired`", "(RB-hold-device.md#an-impaired-volume)", "`RetirementRequested`",
                     "(RB-retirement.md)", "records no outcome of its create", "under that token",
                     "outcome as unknown", "`Unobserved`"):
            with self.subTest(mark):
                self.assertIn(mark, lone)
        with self.subTest("no replacement"):
            self.assertNotIn("a confirmed loss with no replacement", lone)
        # Every state a shard row can print has its place in the clause: the variants of `ShardState`.
        for state in ("Protected", "Initial", "Enrolling", "NoCandidate", "Closed", "StandbyUnknown", "OwnerUnknown",
                      "VolumeImpaired", "LossUnconfirmed", "Replacing", "ReplacementHeld", "ReplacementExhausted",
                      "RetirementRequested", "Unobserved"):
            with self.subTest(state=state):
                self.assertIn(f"`{state}`", lone)
        watch = self.step(name, "A1").partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        with self.subTest("step A1"):
            self.assertIn("`VolumeImpaired` on a row that left `Replacing`", watch)

    def test_a_committed_hold_runbook_escalates_a_confirmed_lone_loss_to_the_provider_under_a_hold_and_under_none(
            self):
        # The plan gives a confirmed lone loss the row `Replacing` at `Open` with no read of a hold, and under each
        # of the three holds it plans no create for that row. A volume lost alone passes no step 3, so the
        # procedure has opened no provider case for it, and the hold's escalation goes to the owner alone. So
        # the row's case in step A1 carries its own act for a hold that reads true and for all three false, the
        # hold check ahead of the cases sends a row under a hold to that case, and the `LossUnconfirmed` case
        # escalates its own reading.
        name = "RB-correlated-hold.md"
        hold = committed(f"{rd.RUNBOOKS}{name}")
        watch = step_field(hold, "A1", "Deviation")
        check = ("`Replacing` in any phase for many ticks or past the timeout: first read `holds.operator`, "
                 "`holds.zone_host` and `holds.warm_up`, and while one of them reads true treat the stall as "
                 "hold-driven as step 5's Deviation does. One `Replacing` case below is read under a hold as well, "
                 "the row at `Open` or `Issued` whose loss is confirmed, and it states its act for a hold that reads "
                 "true and for all three false; read the other `Replacing` cases below only while all three read "
                 "false. Then, under a hold as under none, read `complete` and the active volume's health as step "
                 "5's Deviation does. With all three holds false, while the loss is not confirmed on a complete view, "
                 "the replace step sends no create, waits at `Open` and `Issued`, and at `Created` only retires a "
                 "created volume that reads lost or that it rejected. Under a hold the plan gives the row of a volume "
                 "lost alone no replace step, so the step takes none of these acts: `replacements` puts the operator "
                 "hold and the zone host hold ahead of the arm of a loss not confirmed on a complete view, and `plan` "
                 "returns ahead of `replacements` under the warm-up hold (`failover/zone_loop/plan.rs`). `Replacing` "
                 "with `phase` `Issued` for many ticks:")
        with self.subTest("the hold check sends a row under a hold to the case of a confirmed loss"):
            self.assertTrue(watch.startswith(check), watch[:len(check)])
            self.assertNotIn("read the `Replacing` cases below only", watch)
        with self.subTest("the replace step's acts are stated for three holds that read false alone"):
            self.assertNotIn("as step 5's Deviation does: while the loss is not confirmed", watch)
            self.assertEqual(watch.count("at `Created` only retires a created volume"), 1)
        opens = "`Replacing` at `Open` or `Issued` past the timeout with the loss confirmed"
        case = watch.partition(opens)[2].partition("`Replacing` at `Created` past the timeout")[0]
        reads = (", under a hold or under none: the replacement has not completed and the shard has no volume to "
                 "serve from. `assess` returns `Replacing` at `Open` for a lone loss it confirmed and reads no hold, "
                 "and `plan` calls it ahead of its return under the warm-up hold (`failover/zone_loop/plan.rs`), so "
                 "the row reads the same under each of the three holds as under none. This procedure opens no "
                 "provider case for a volume lost alone ahead of this step: step 3 opens one for a held "
                 "replacement, and a lone loss does not pass step 3. So this case opens it on both sides.")
        with self.subTest("the case states the row's reading and where the provider case is opened"):
            self.assertTrue(case.startswith(reads), case[:len(reads)])
        unheld_side = case.partition("With all three holds false:")[2].partition("With a hold true:")[0]
        held_side = case.partition("With a hold true:")[2].partition("A row stays at `Open`")[0]
        with self.subTest("the act with all three holds false"):
            self.assertEqual(unheld_side.strip(),
                             "escalate to `{escalation_provider}` with the zone's volumes and to "
                             "`{escalation_owner}` with the rows, and record that the row read a confirmed loss "
                             "whose replacement has not completed.")
        with self.subTest("the act with a hold true"):
            self.assertEqual(held_side.strip(),
                             "the hold stops the create, as step 5's Deviation reads the three holds, and its "
                             "escalation to `{escalation_owner}` does not stand in for the provider case, since the "
                             "volume stays lost whatever the hold reads. Escalate to `{escalation_provider}` with "
                             "the zone's volumes, and to `{escalation_owner}` with the rows and the hold, and record "
                             "both readings: the stall as hold-driven, and the row as a confirmed loss whose "
                             "replacement has not completed.")
        for side, text in (("all three false", unheld_side), ("a hold true", held_side)):
            with self.subTest("each side names both escalations", side=side):
                self.assertEqual(sorted(set(ESCALATION.findall(text))),
                                 ["{escalation_owner}", "{escalation_provider}"])
        ends = ("A row stays at `Open` while the replacements in flight stand at their bound "
                "(`replacements_inflight_max`). On this tree no production path issues a create, under a hold or "
                "under none: the loop's actuation is behind `StandbyGate` (step 2's Deviation), so the end of a hold "
                "issues none, and the warm-up hold stays on for a run whose every admitted directory listed a host "
                "in the zone ([RB-route-control-plane](RB-route-control-plane.md)). So every confirmed lone loss "
                "ends at this escalation, and none waits for a hold to end.")
        with self.subTest("the case ends on what this tree issues"):
            self.assertEqual(case[case.find("A row stays at `Open`"):].strip(), ends)
        # The two steps the case names: step 3 opens the provider case of a held replacement, and step 5's hold
        # check, which stands behind that case, escalates to the owner alone.
        with self.subTest("step 3 opens the provider case the case names"):
            self.assertTrue(step_field(hold, "3", "Action").startswith(
                "open a case with `{escalation_provider}` naming every impaired or lost volume."))
        with self.subTest("step 5's hold check escalates to the owner alone"):
            self.assertIn("Record the stall as hold-driven and escalate to `{escalation_owner}` with the hold:",
                          step_field(hold, "5", "Deviation"))
        with self.subTest("step 2's Deviation names the gate"):
            self.assertIn("on this tree no production path writes one, since the loop's actuation is behind "
                          "`StandbyGate`", step_field(hold, "2", "Deviation"))
        with self.subTest("the control-plane guide states the warm-up hold's stay"):
            guide = " ".join(committed(f"{rd.RUNBOOKS}RB-route-control-plane.md").split())
            self.assertIn("The warm-up hold stays on for a run whose every admitted directory listed a host in the "
                          "zone", guide)
        # The `LossUnconfirmed` case escalates unresolved evidence alone, and the sentences on a confirmed loss
        # stand in the case of the row that reads one.
        unconfirmed = watch.partition("`LossUnconfirmed` past the timeout, under a hold or under none:")[2].partition(
            "`VolumeImpaired` on a row that left `Replacing`")[0]
        with self.subTest("the `LossUnconfirmed` case escalates its own reading"):
            self.assertTrue(unconfirmed.strip().endswith(
                "The row fences nothing, and the owner may still serve from the recorded active volume. Escalate to "
                "`{escalation_provider}` with the zone's volumes and to `{escalation_owner}` with the rows, and "
                "record that the row read unresolved evidence."), unconfirmed[-260:])
            for gone in ("a confirmed loss with no replacement", "every confirmed lone loss", "which of the two"):
                self.assertNotIn(gone, unconfirmed)
        with self.subTest("the header's Verification row names the hold of a row read under one"):
            self.assertIn("and step A1's escalation is acknowledged with which of the three it read. For a row at "
                          "`Open` or `Issued` that step A1 read under a hold, the escalation also names the hold, "
                          "and the record states the stall as hold-driven beside the confirmed loss. At `Issued` the "
                          "receipt records no outcome of its create", self.row(name, "Verification"))
        # The code the case is written from. `assess` names no hold and gives a lone loss it confirmed the row at
        # `Open`; `plan` calls it ahead of the warm-up return, and the replace steps are chosen behind that return,
        # where the operator hold and the zone host hold stand ahead of each arm that advances the `Replacing` row of a
        # volume lost alone. One arm stands ahead of the two holds, the latch of a due hold, and `hold_due` needs
        # another impaired or lost volume of the zone, so it advances no lone loss.
        crates = ROOT / "crates"
        plan = (crates / "kestrike/src/failover/zone_loop/plan.rs").read_text(encoding="utf-8")
        loop = (crates / "kestrike/src/failover/zone_loop/mod.rs").read_text(encoding="utf-8")
        service = (crates / "kestrike-reconciler/src/run.rs").read_text(encoding="utf-8")

        def body(text, opening):
            """The function of `text` that `opening` starts, up to the brace that closes a method."""
            self.assertEqual(text.count(opening), 1, opening)
            return text[text.index(opening):text.index("\n    }\n", text.index(opening))]
        assess = body(plan, "    fn assess(&self, records: &'a ShardRecords, ends: &[Host]) -> (ShardPlan, Work<'a>) {")
        with self.subTest("`assess` reads no hold and returns the row at `Open` for a loss it provisions"):
            self.assertEqual(re.findall(r"\b[Hh]olds\b", assess), [])
            self.assertEqual(assess.count("Decision::Provision(_) => {\n                        return done("
                                          "ShardState::Replacing { phase: Phase::Open }, None);"), 1)
        order = ("let (mut plan, work) = zone.assess(records, &ends);",
                 "if holds.warm_up {\n        return idle(holds, shards, inflight);\n    }",
                 "let replaces = zone.replacements(&ordered, &shards, (holds, &steps));")
        with self.subTest("`plan` calls `assess`, then returns under the warm-up hold, then chooses replace steps"):
            self.assertEqual([plan.count(code) for code in order], [1, 1, 1])
            places = [plan.index(code) for code in order]
            self.assertEqual(places, sorted(places))
        for code in ("let held = holds.operator || holds.zone_host;",
                     "(ShardState::Replacing { .. }, Some(_)) if hold_due(records) => true,\n"
                     "                _ if held => false,\n"
                     "                (ShardState::Replacing { .. }, Some(receipt)) if unit(receipt) => true,\n"
                     "                (ShardState::Replacing { .. }, Some(_)) "
                     "if !complete_loss(judged, needed) => true,"):
            with self.subTest("the two holds stand ahead of each arm that advances a lone loss's `Replacing` row, "
                              "behind the latch of a due hold", code=code):
                self.assertEqual(plan.count(code), 1)
        with self.subTest("the latch of a due hold needs another impaired or lost volume"):
            due = plan[plan.index("pub(crate) fn hold_due(records: &ShardRecords) -> bool {"):]
            self.assertEqual(due[:due.index("\n}\n")].count("\n    lost && judged.others > 0 && unheld"), 1)
        # No production path issues a create: the service calls the loop's `tick` and `deadline` alone, `tick`
        # surveys and runs no step, and the call that runs a plan takes the gate, whose constructor is a test
        # build's.
        with self.subTest("the service calls `tick` and `deadline` alone"):
            self.assertEqual(re.findall(r"\bzone_loop\s*\.\s*(\w+)\(", service), ["tick", "deadline"])
        with self.subTest("`tick` surveys and runs no step"):
            tick = body(loop, "    pub fn tick(")
            self.assertEqual(tick.count("let survey = self.survey(directory, sources, now_us);"), 1)
            self.assertNotIn("actuate", tick)
        for path, code in (("kestrike/src/failover/zone_loop/actuate.rs",
                            "pub fn actuate(\n        &mut self,\n        gate: &StandbyGate,"),
                           ("kestrike/src/failover/reconcile.rs",
                            "#[cfg(test)]\n    pub fn qualified() -> Self {\n        Self(())\n    }")):
            with self.subTest("the gate the sentence names", path=path, code=code):
                self.assertEqual((crates / path).read_text(encoding="utf-8").count(code), 1)

    def test_a_committed_hold_runbook_keeps_what_step_x1_reads_while_the_decoder_is_blocked(self):
        name = "RB-correlated-hold.md"
        kept = self.step(name, "X1").partition("**Evidence:**")[2]
        # Step X1 records the row and the item's `ver` while the decoder is blocked, and its Deviation the gauge.
        for mark in ("the record where the decoder read it", "the row and the item's `ver`", "the gauge"):
            with self.subTest(mark):
                self.assertIn(mark, kept)
        with self.subTest("the header's Evidence row"):
            self.assertIn("for step X1 the item's `ver`", self.row(name, "Evidence"))

    def test_a_committed_hold_runbook_marks_the_decision_of_step_x2_blocked(self):
        # Step X2's effect and action are blocked, and no ruling names who decides an exit at the last generation.
        authority = self.row("RB-correlated-hold.md", "Decision authority")
        blocked = authority.partition("step X2")[2].partition("For the release")[0]
        for mark in (rd.TBD, "`{escalation_owner}`"):
            with self.subTest(mark):
                self.assertIn(mark, blocked)

    def test_a_committed_hold_runbook_confirms_an_exhausted_generation_by_the_record_alone(self):
        confirm = self.step("RB-correlated-hold.md", "X1")
        action = confirm.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        # The gauge is the highest generation over the shards the tick read: it can refute the row and names no shard.
        gauge = action.partition("`zones.budgets.generation`")[2]
        for mark in ("names no shard", "only in a zone of one shard", "refutes the row"):
            with self.subTest(mark):
                self.assertIn(mark, gauge)
        with self.subTest("one of the two"):
            self.assertNotIn("Until one of the two exists", action)
        with self.subTest("the Deviation"):
            self.assertIn("gauge", confirm.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0])

    def test_a_committed_store_runbook_lists_each_alarm_a_guide_sends_to_it_and_covers_its_log_steps(self):
        name = "RB-store-degraded.md"
        sent = set()
        for guide in sorted((ROOT / rd.RUNBOOKS).glob("RB-route-*.md")):
            for alarm, line in table_lines(guide.read_text(encoding="utf-8")):
                if any(file == name for file, _ in GUIDE_LINK.findall(line.split("|")[5])):
                    sent.add(alarm)
        # The scan reads the guides' decision rows: it finds the rows that name the runbook for one of their cases.
        self.assertLessEqual({"store-unread", "warm-up-unended", "publication-stuck", "store-regression"}, sent)
        points = self.row(name, "Entry points")
        for alarm in sorted(sent):
            with self.subTest(alarm):
                self.assertIn(f"`{alarm}`", points)
        # The header rows cover steps L1 and L2 as they cover the outage and the restore.
        for row, mark in (("Decision authority", "step L1"), ("Decision authority", "step L2"),
                          ("Evidence", "its raw item and its `ver`"), ("Evidence", "the escalation record"),
                          ("Required access", "the host's watermark log for step L2 (`TBD - BLOCKS EXECUTION`)"),
                          ("Global abort", "start a host owner's client over a watermark log")):
            with self.subTest(row=row, mark=mark):
                self.assertIn(mark, self.row(name, row))

    def test_a_committed_runbook_names_every_format_family_and_blocks_a_read_of_the_sealed_status(self):
        families = (ROOT / "crates/kestrike/src/failover/rollout/formats.rs").read_text(encoding="utf-8")
        count = re.search(r"pub const COUNT: usize = (\d+);", families)
        assert count is not None
        compare = self.step("RB-rollback.md", 1)
        listed = compare.partition("`Family` in `failover/rollout/formats.rs`: ")[2].partition(")")[0]
        self.assertEqual(len(listed.split(", ")), int(count.group(1)), listed)
        self.assertIn("attachment era", listed)
        detach = self.step("RB-attach-slots.md", "E1").partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        self.assertIn("in the sealed status", detach)
        self.assertIn(rd.TBD, detach.partition("in the sealed status")[2])

    def test_a_committed_wave_and_its_stop_state_what_done_shows(self):
        wave = (ROOT / rd.RUNBOOKS / "RB-wave.md").read_text(encoding="utf-8")
        outcome = re.search(r"^\| Outcome \|.*$", wave, re.M)
        assert outcome is not None
        self.assertIn("hosts that own a shard", outcome.group())
        self.assertIn("A host of the color that owns no shard", " ".join(wave.split()))
        stop = (ROOT / rd.RUNBOOKS / "RB-emergency-stop.md").read_text(encoding="utf-8")
        verification = re.search(r"^\| Verification \|.*$", stop, re.M)
        assert verification is not None
        self.assertIn("`gate.state` reads `Halted`, `Held` or `Done`", verification.group())
        for mark in ("covers the release's restarts only",
                     "an unreleased handoff can still stand, and step 2 abandons it"):
            self.assertIn(mark, verification.group())

    def test_a_committed_runbook_writes_a_gate_state_in_the_form_of_the_field_it_reads(self):
        # The sealed field's values are the labels the status contract holds, and no other: a label the contract
        # gains is a value the rule has to know.
        contract = json.loads(committed("crates/kestrike/src/failover/report/status_contract.json"))
        self.assertEqual(sorted(contract["labels"]["gate.state"]),
                         sorted([*(name.lower() for name in GATE_STATES), *SEALED_ONLY]))
        texts = indexed_runbooks()
        self.assertEqual({name: wrong for name, text in texts.items() if (wrong := miswritten_gate_states(text))}, {})
        self.assertIn("`gate.state` reads `Halted` or `Held` on each later tick", texts[f"{rd.RUNBOOKS}RB-wave.md"])
        # RB-handoff names the gate's state without the field, so the rule above reads none of these three; its one
        # status surface is `status.json`, and step 3 writes the state as that file prints it and the reason as a label.
        handoff = " ".join(texts[f"{rd.RUNBOOKS}RB-handoff.md"].split())
        for said in ("once the gate reads `Halted` with `progress-unverified` it refuses every handoff under a new id "
                     "`halted`",
                     "until then it reads `Held` with `resumed`, or `moved` when the record changed",
                     "while the gate reads `Held` with `resumed`, the target proof reads"):
            self.assertIn(said, handoff)
        for text, wrong in (
                ("`gate.state` reads `halted`.", [("gate.state", "halted")]),
                ("`gate.state` reads `Halted`, `held` or\n  `done` with no admission.",
                 [("gate.state", "held"), ("gate.state", "done")]),
                ("`gate.state` moves to `admitting`, then `verifying`; the first admission is the canary.",
                 [("gate.state", "admitting"), ("gate.state", "verifying")]),
                ("`gate.state` `Idle` and `idle`, or `Done`.", [("gate.state", "idle")]),
                ("`gate.state` reads `Halted`, or `held`, and `done`.",
                 [("gate.state", "held"), ("gate.state", "done")]),
                ("`zones.gate.state` reads `Halted`.", [("zones.gate.state", "Halted")]),
                ("`zones.gate.state` reads `halted` and `gate.state` reads `Halted`.", []),
                ("`zones.gate.state` reads `halted` and `gate.state` reads `halted`.", [("gate.state", "halted")]),
                ("`gate.state` reads `Held`, `Halted` or `zones.gate.state` reads `Done`.",
                 [("zones.gate.state", "Done")]),
                ("`gate.state` and `zones.gate.state` read `Halted`.", [("zones.gate.state", "Halted")]),
                ("`gate.state` `Idle` or `Done`, read from `status.json`; the entry reads `entries.hold` `held`.", []),
                ("`gate.state` reads one of five states. `admitting`: the tick admitted a restart.", []),
                ("`gate.state` in `status.json` reads `halted`.", [("gate.state", "halted")]),
                ("`gate.state`, which `status.json` prints, reads `Halted`, `held` or `done`.",
                 [("gate.state", "held"), ("gate.state", "done")]),
                ("`gate.state` of `{state_dir}/status.json` moves to `admitting`.", [("gate.state", "admitting")]),
                ("`gate.state` in `status.json` reads `Halted`.", []),
                ("`gate.state` and `gate.reason` of `status.json` read `halted` and `wave-halted`.", []),
                ("`gate.state` stands in `status.json`. The sealed status reads `halted`.", []),
                ("`gate.state` reads `HALTED`.", [("gate.state", "HALTED")]),
                ("`zones.gate.state` reads `HALTED`, `halted` or `hEld`.",
                 [("zones.gate.state", "HALTED"), ("zones.gate.state", "hEld")]),
                ("`gate.state` reads `Halted`, `HELD` or `done`.", [("gate.state", "HELD"), ("gate.state", "done")]),
                ("`gate.state` reads `HALTING` with `Wave-Halted`.", []),
                ("`gate.state` ([reading the status](README.md#reading-the-reconciler-status)) reads `halted`.",
                 [("gate.state", "halted")]),
                ("`zones.gate.state`, read as [the README](../failover/README.md#status) says, is `Held` or `done`.",
                 [("zones.gate.state", "Held")]),
                ("`gate.state` is read as [the README](README.md) says. The sealed status reads `halted`.", []),
                ("``gate.state`` reads ``halted``.", [("gate.state", "halted")]),
                ("`` zones.gate.state `` reads ``` Held ``` or `done`.", [("zones.gate.state", "Held")]),
                ("``gate.state`` reads ``Halted``, then `` `halted` `` in a sample.", []),
                ("`zones.gate.state` reads `Absent`.", [("zones.gate.state", "Absent")]),
                ("`zones.gate.state` reads `absent`, then `Idle`.", [("zones.gate.state", "Idle")]),
                ("`gate.state` reads `absent`.", [("gate.state", "absent")]),
                ("`gate.state` reads `Absent` or `halted`.", [("gate.state", "Absent"), ("gate.state", "halted")]),
                ("`gate.state` reads `Held`/`halted`.", [("gate.state", "halted")]),
                ("`gate.state` reads `Held` (`halted` after a halt) & `done`.",
                 [("gate.state", "halted"), ("gate.state", "done")]),
                ("`zones.gate.state` reads `held`; later `Done`.", [("zones.gate.state", "Done")]),
                # A state of another record reads as the field's where no span stands between; behind its own
                # field, as the runbooks write it, it ends the reading.
                ("`gate.state` reads `Idle`, while the hold reads `held`.", [("gate.state", "held")]),
                ("`gate.state` reads `Idle`, while `entries.hold` reads `held`.", []),
                ("The gate reads `halted` with `progress-unverified`.", [])):
            with self.subTest(text):
                self.assertEqual(miswritten_gate_states(text), wrong)

    def test_a_committed_runbook_declares_the_read_role_of_each_read_its_steps_make(self):
        texts = indexed_runbooks()
        missing = {}
        for name, text in texts.items():
            lacks = step_reads_undeclared(text, inherited_access(text, texts, indexed_files()))
            if lacks:
                missing[name] = lacks
        self.assertEqual(missing, {})
        # A runbook's parent is the index entry its row names, read from that entry's file: below a directory, and
        # under a name that is not its id.
        files = {"RB-stop": f"{rd.RUNBOOKS}routes/RB-stop.md", "RB-wave": f"{rd.RUNBOOKS}wave/main.md"}
        planted = {files["RB-stop"]: "| Required access | As [RB-wave](../wave/main.md); the stop. |\n",
                   files["RB-wave"]: "| Required access | `{state_dir}` of the wave. |\n"}
        self.assertEqual(inherited_access(planted[files["RB-stop"]], planted, files),
                         "| Required access | `{state_dir}` of the wave. |")
        self.assertEqual(inherited_access(planted[files["RB-wave"]], planted, files), "")

        def runbook(action, access="`{escalation_owner}`"):
            return f"| Required access | {access}. |\n\n## Procedure\n\n### Step 1: Read\n\n- **Action:** {action}\n"
        for action, roles in (
                ("`aws ec2 describe-volumes`", ["{ec2_read_role}"]),
                ("the read under\n  `--profile {ec2_read_profile}`", ["{ec2_read_role}"]),
                ("`aws dynamodb scan`", ["{store_read_role}"]),
                ("[a record](README.md#reading-a-store-record)", ["{store_read_role}"]),
                ("the shard-record\n  read", ["{store_read_role}"]),
                ("read every shard\n  record", ["{store_read_role}"]),
                ("edit `{directory_file}`", ["{directory_file}"]),
                ("[the edit](README.md#editing-the-directory-file)", ["{directory_file}", "{directory_lock}"]),
                ("the operator hold with\n  [RB-zone-hold](RB-zone-hold.md)", ["{directory_file}", "{directory_lock}"]),
                ("take `{directory_lock}`", ["{directory_lock}"]),
                ("`status.json`", ["{state_dir}"]),
                ("[the status](README.md#reading-the-reconciler-status)", ["{state_dir}"]),
                ("the journal under `{state_dir}`", ["{state_dir}"]),
                ("`{origin_rate_source}`", ["{origin_rate_source}"]),
                ("[a report](README.md#reading-a-host-report)", ["{report_viewer}"])):
            with self.subTest(action):
                self.assertEqual(step_reads_undeclared(runbook(action)), roles)
                self.assertEqual(step_reads_undeclared(runbook(action, "; ".join(f"`{role}`" for role in roles))), [])
                self.assertEqual(step_reads_undeclared(runbook(action), "; ".join(roles)), [])
        for label, text, lacks in (
                ("a denied read of the status", runbook(f"{NO_STATUS_READ} either"), []),
                ("the denial on two lines", runbook("The shard rows of `status.json` are no such\n  list either"), []),
                ("no step heading", runbook("`status.json`").replace("### Step 1: Read", "Read"), ["### Step"]),
                ("a heading of another word",
                 runbook("`status.json`", "`{state_dir}`").replace("### Step 1", "### Steps"), ["### Step"]),
                ("a level-four heading", runbook("`status.json`", "`{state_dir}`").replace("### Step", "#### Step"),
                 ["### Step"]),
                ("a heading inside a line",
                 runbook("`status.json`", "`{state_dir}`").replace("### Step", "See ### Step"), ["### Step"]),
                ("a heading with no body", runbook("x").partition("- **Action:**")[0], ["### Step"]),
                ("a heading that names a read and has no body",
                 runbook("x", "`{state_dir}`").partition("- **Action:**")[0].replace("Read", "Read `status.json`"),
                 ["### Step"]),
                ("headings with no body",
                 runbook("x").partition("- **Action:**")[0] + "### Step 2: Act\n", ["### Step"]),
                ("a read in a later step", runbook("x") + "\n### Step 2: Read `status.json`\n\n- **Action:** y\n",
                 ["{state_dir}"]),
                ("a read in a step's heading", runbook("x").replace("Read", "Read `status.json`"), ["{state_dir}"]),
                ("an empty step ahead of an appendix",
                 runbook("x").partition("- **Action:**")[0] + "## Appendix\n\nNotes.\n", ["### Step"]),
                ("a step that holds a level-four heading alone",
                 runbook("x").partition("- **Action:**")[0] + "#### Details\n", ["### Step"]),
                ("a step whose text stands under a level-four heading",
                 runbook("x").partition("- **Action:**")[0] + "#### Details\n\n- **Action:** `status.json`\n",
                 ["{state_dir}"]),
                ("an empty step ahead of one with a body",
                 runbook("x").partition("- **Action:**")[0] + "### Step 2: Act\n\n- **Action:** `status.json`\n",
                 ["{state_dir}"]),
                ("a read in an appendix behind the steps", runbook("x") + "\n## Appendix\n\n`status.json`\n",
                 ["{state_dir}"]),
                ("a step heading inside a fenced block alone",
                 runbook("x").replace("### Step 1: Read\n", "```\n### Step 1: Read\n") + "```\n", ["### Step"]),
                ("a step heading inside a block fenced by tildes alone",
                 runbook("x").replace("### Step 1: Read\n", "~~~\n### Step 1: Read\n") + "~~~\n", ["### Step"]),
                ("a step whose body is one fenced block",
                 runbook("x").replace("- **Action:** x\n", "```\naws ec2 describe-volumes\n```\n"), ["### Step"]),
                ("a step whose fenced block holds a line that starts with #",
                 runbook("x").replace("- **Action:** x\n", "```\n# read the volumes\naws ec2 describe-volumes\n```\n"),
                 ["### Step"]),
                ("a fenced example ahead of the first step",
                 runbook("x").replace("## Procedure\n", "## Procedure\n\n```\n### Step 9: Shown\n`status.json`\n```\n"),
                 []),
                ("a step heading inside a longer fenced block that holds a shorter fence line",
                 runbook("x").replace("### Step 1: Read\n", "````\n```\n### Step 1: Read\n") + "```\n````\n",
                 ["### Step"]),
                ("a step heading inside a comment block",
                 runbook("x").replace("### Step 1: Read\n", "<!--\n### Step 1: Read\n") + "-->\n", ["### Step"]),
                ("a line continued right behind the word aws",
                 runbook("run\n\n```\naws \\\nec2 describe-volumes --profile {ec2_read_profile}\n```"),
                 ["{ec2_read_role}"]),
                ("a step that holds a comment on one line alone",
                 runbook("x").partition("- **Action:**")[0] + "<!-- to be written -->\n", ["### Step"]),
                ("a step that holds a comment block alone",
                 runbook("x").partition("- **Action:**")[0] + "<!--\nto be written\n-->\n", ["### Step"]),
                ("a step that holds an anchor alone",
                 runbook("x").partition("- **Action:**")[0] + '<a id="read"></a>\n', ["### Step"]),
                ("a step heading behind three blanks",
                 runbook("`status.json`").replace("### Step 1: Read", "   ### Step 1: Read"), ["{state_dir}"]),
                ("a step heading behind a quote marker",
                 runbook("`status.json`", "`{state_dir}`").replace("### Step 1: Read", "> ### Step 1: Read"),
                 ["### Step"]),
                ("a step with a field and a fenced command", runbook("run\n\n```\naws ec2 describe-volumes\n```"),
                 ["{ec2_read_role}"]),
                ("a read inside a comment block of a step", runbook("x") + "\n<!--\n`status.json`\n-->\n",
                 ["{state_dir}"]),
                ("a status link behind ./", runbook("[the status](./README.md#reading-the-reconciler-status)"),
                 ["{state_dir}"]),
                ("a status link in angle brackets", runbook("[the status](<README.md#reading-the-reconciler-status>)"),
                 ["{state_dir}"]),
                ("a status link with a title",
                 runbook('[the status](README.md#reading-the-reconciler-status "the status")'), ["{state_dir}"]),
                ("a store-record link behind ./", runbook("[a record](./README.md#reading-a-store-record)"),
                 ["{store_read_role}"]),
                ("a directory-edit link behind ./", runbook("[the edit](./README.md#editing-the-directory-file)"),
                 ["{directory_file}", "{directory_lock}"]),
                ("a host-report link behind ./", runbook("[a report](./README.md#reading-a-host-report)"),
                 ["{report_viewer}"]),
                ("a link to another section of the README",
                 runbook("[the rules](./README.md#rules-every-runbook-follows)"), []),
                ("the README named with no section", runbook("see [the README](README.md) and README.md"), []),
                ("a step that holds a link reference definition alone",
                 runbook("x").partition("- **Action:**")[0] + "[note]: https://example.invalid\n", []),
                ("a step that holds a rule alone", runbook("x").partition("- **Action:**")[0] + "---\n", []),
                ("a step that holds an empty list marker alone",
                 runbook("x").partition("- **Action:**")[0] + "-\n", [])):
            with self.subTest(label):
                self.assertEqual(step_reads_undeclared(text), lacks)

    def test_a_committed_orphan_proof_reads_every_shard_record_of_the_zone(self):
        prove = self.step("RB-orphan-cleanup.md", 2)
        action = prove.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("every shard record and every receipt of the store table", "aws dynamodb scan",
                     "--consistent-read", "`shard#`", "`replacement#`", "to its last page"):
            self.assertIn(mark, action)
        self.assertNotIn("by the shard rows of `status.json`", action)
        holds = prove.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("no shard record of the table", holds)

    def test_a_committed_cap_raise_is_irreversible_and_a_stop_records_its_decision_on_closing(self):
        census = (ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8")
        raised = self.step("RB-census.md", 3)
        self.assertIn("IRREVERSIBLE", raised.partition("**Effect:**")[2].partition("- **Precondition:**")[0])
        highest = re.search(r"^\| Highest effect and overlays \|.*$", census, re.M)
        assert highest is not None
        self.assertIn("IRREVERSIBLE", highest.group())
        back = raised.partition("**Rollback or roll-forward:**")[2].partition("- **Evidence:**")[0]
        self.assertIn("none for the census", back)
        stop = (ROOT / rd.RUNBOOKS / "RB-emergency-stop.md").read_text(encoding="utf-8")
        outcome = re.search(r"^\| Outcome \|.*$", stop, re.M)
        verification = re.search(r"^\| Verification \|.*$", stop, re.M)
        assert outcome is not None and verification is not None
        self.assertIn("where step 3's recorded decision is to close", outcome.group())
        self.assertIn("the decision on closing writable traffic is recorded, to close or not", verification.group())
        close = self.step("RB-emergency-stop.md", 3)
        self.assertIn("to close or not", close.partition("**Evidence:**")[2])

    def test_a_committed_handoff_proves_an_active_target_and_verifies_a_resumed_one(self):
        text = (ROOT / rd.RUNBOOKS / "RB-handoff.md").read_text(encoding="utf-8")
        proof = self.step("RB-handoff.md", 1).partition("**Target proof:**")[2].partition("- **Action:**")[0]
        self.assertIn("reads `active` in `{directory_file}`", proof)
        verification = re.search(r"^\| Verification \|.*$", text, re.M)
        assert verification is not None
        for mark in ("`E + 2`", "resumed in place", "names the original owner at its `(g, E)`", "released"):
            self.assertIn(mark, verification.group())
        compare = self.step("RB-rollback.md", 1)
        self.assertIn("holds the wave `stale`", compare)

    def test_a_committed_handoff_keeps_its_target_active_through_admission_and_verifies_without_an_exit_report(self):
        request, verify = self.step("RB-handoff.md", 2), self.step("RB-handoff.md", 4)
        before = request.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("`{directory_lock}` is held from step 1's read of `{directory_file}`", before)
        admitted = request.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("The admitted target reads `draining`", admitted)
        ready = verify.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("reads `exited`", "its reports stopped", "the shard record names the target owner"):
            self.assertIn(mark, ready)

    def test_a_committed_zone_return_records_its_origin_baseline_and_a_decommission_reads_each_hosts_headroom(self):
        start, check = self.step("RB-zone-return.md", 3), self.step("RB-zone-return.md", 4)
        self.assertIn("`{origin_baseline}`", start.partition("**Target proof:**")[2].partition("- **Action:**")[0])
        self.assertIn("above `{origin_baseline}`",
                      check.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0])
        retire = self.capacity()
        for mark in ("`headroom.recovery`", "`headroom.attachments`", "`standbys_per_host_max`", "`host_roles_max`",
                     "a fresh report"):
            self.assertIn(mark, retire)

    def test_a_committed_fire_drill_opens_each_clean_twins_window_at_its_injection_and_closes_it_before_any_control(
            self):
        """A control's reports can meet another row than its own: the `registrant_foreign` control sets the flip and
        the `report` withdrawal on an owner entry, which the `retirement-requested` row reads. A twin that runs
        after any control can so run while its own alarm fires, and the drill closes every twin's window first."""
        drill = package(CTX["gamedays"], "GD-14")
        window = ("which opens at the twin's injection and stays open until the alarm delivery time has passed after "
                  "the evaluator records the twin's last report as received; every twin is injected, and its window "
                  "closes, before the first control history is injected, so that each twin runs while no control has "
                  "fired an alarm, its own row's or another row's that the control's reports also meet")
        action, reach = drill["injection"]["action"], drill["oracle"]["reach"]
        self.assertTrue(action.endswith(window), action[-320:])
        self.assertIn("the twin in its own window, which closes before the first control is injected;", reach)
        self.assertTrue(reach.endswith("; a twin whose window the log shows open at or after any control's injection "
                                       "failed to inject"), reach[-140:])
        for text in (action, reach):
            self.assertNotIn("before its control", text)
            self.assertNotIn("after its control", text)
        self.assertIn("no route records a page for a clean twin from its injection until the alarm delivery time "
                      "has passed after the evaluator records its last report as received", drill["oracle"]["expected"])
        self.assertNotIn("within its window", drill["oracle"]["expected"])

    def test_a_committed_fire_drill_injects_each_control_in_a_window_of_its_own_after_the_earlier_alarms_cleared(
            self):
        """The reference evaluator fires a row once when it starts to hold on a series and again only after it stops
        holding (`Series::latch` in `failover/report/alarm_tests/mod.rs`). The controls of `registrant_foreign` and
        `retirement_requested` write one series, host 1's entry of shard 1, and the first also meets the second's
        row, so a control injected while an earlier control's alarm fires can record no page of its own, and a page
        of that row still on its way could be taken for the later control's. Each control runs alone, after the
        earlier alarms cleared, in a window with a finite end, and a page counts for a drilled alarm only by the
        firing it names, one the evaluator records on a report of that alarm's own control (`Fired`)."""
        drill = package(CTX["gamedays"], "GD-14")
        action, reach, expected = drill["injection"]["action"], drill["oracle"]["reach"], drill["oracle"]["expected"]
        alone = ("into the staging evaluator, each control in an observation window of its own, which opens at the "
                 "control's injection, stays open until the route of every alarm the evaluator records the control "
                 "as raising, its own row's or another row's that its reports also meet, has recorded that alarm or "
                 "the alarm delivery time has passed after the evaluator records the control's last report as "
                 "received, whichever comes first, and closes once an operator has then cleared each of those "
                 "alarms; no control is injected while another control's window is open, so that each control is "
                 "injected while no earlier control's alarm fires and its row fires anew on its own reports; and "
                 "the clean twin of each drilled alarm, ")
        self.assertIn(alone, action)
        refused = ("; a control whose injection the log shows while another control's window is open, or while the "
                   "evaluator records an alarm an earlier control raised as still firing, failed to inject; a twin "
                   "whose window the log shows open at or after any control's injection failed to inject")
        self.assertTrue(reach.endswith(refused), reach[-320:])
        self.assertNotIn("recorded it, failed to inject", reach)
        counted = ("and each remaining paging route records the page of the alarm drilled for it; a page counts for a "
                   "drilled alarm only where it names the firing it delivers, by the row, the series and the record "
                   "time the evaluator records for that firing, and the evaluator records that firing on a report of "
                   "that alarm's own control; a page that names no firing, or a firing on another control's report, "
                   "counts for no drilled alarm, whenever it arrives; each drilled page's delivery time, a "
                   "structural safety alarm's included, is measured from its own injection against the alarm "
                   "delivery time")
        self.assertIn(counted, expected)
        self.assertNotIn("at or after the injection of that alarm's own control", expected)
        self.assertEqual(drill["prerequisites"][2],
                         "the alarm catalog's routes and the staging evaluator (O-6), with the evaluator's record of "
                         "each firing and that firing's name on the page its route records: " + rd.TBD)
        self.assertEqual(len(drill["prerequisites"]), rd.GAMEDAY_PREREQUISITES["GD-14"])
        self.assertLess(action.index("each control in an observation window of its own"),
                        action.index("and the clean twin of each drilled alarm"))
        self.assertEqual(drill["restoration"]["steps"], "an operator clears each drilled alarm")

    def test_a_committed_return_reads_a_later_checkpoint_as_expected_and_a_batched_resume_takes_two_persons(self):
        compare = self.step("RB-zone-return.md", 2)
        action = compare.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        self.assertIn("compare its owner, active volume and generation with the baseline", action)
        self.assertIn("a checkpoint later than the baseline's is the expected reading", action)
        self.assertNotIn("generation and checkpoint with the baseline", action)
        deviation = compare.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("a record's owner, active volume or generation differs from the baseline", deviation)
        start = self.step("RB-wave.md", 2)
        self.assertIn("TWO-PERSON-REQUIRED when the batch carries a `Resume`",
                      start.partition("**Effect:**")[2].partition("- **Precondition:**")[0])
        halted = start.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("under step 6's precondition, target proof and approval", halted)
        handoff = (ROOT / rd.RUNBOOKS / "RB-handoff.md").read_text(encoding="utf-8")
        verification = re.search(r"^\| Verification \|.*$", handoff, re.M)
        assert verification is not None
        self.assertIn("released by an approved `Abandon`", verification.group())
        self.assertNotIn("retry's evidence", verification.group())
        self.assertIn("`rebuilding` while a host of the zone has sent no report", self.step("RB-rollback.md", 1))

    def test_a_committed_drain_settles_the_handoffs_that_target_its_host_before_the_edit(self):
        drain = self.step("RB-handoff.md", 5)
        before = drain.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("no unreleased handoff of the deploy gate targets the host", rd.TBD,
                     "sends no handoff for a shard whose record names the host standby"):
            self.assertIn(mark, before)
        after = drain.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        self.assertIn("read the zone's shard records again after the edit", after)

    def test_a_committed_rollback_waits_for_the_actions_that_refuse_it_busy(self):
        before = self.step("RB-rollback.md", 2).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("every unreleased restart of another release and every unreleased handoff reads verified", before)
        self.assertIn("A restart of this release may stand", before)

    def test_a_committed_rollback_reads_every_state_an_accepted_command_leaves_and_routes_a_hold_and_a_halt(self):
        # An accepted rollback reads any installed-wave state in its own tick; `Held` and `Halted` are read on.
        submit = self.step("RB-rollback.md", 2)
        seen = submit.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("it reads `Accepted`", seen)
        self.assertIn("`gate.state` reads one of five states", seen)
        for state in ("`Admitting`:", "`Verifying`:", "`Held` with its reason:", "`Halted` with its reason:",
                      "`Done`:"):
            self.assertIn(state, seen)
        for mark in ("the tick latches again after it takes the command",
                     "at once where no host of the color owns a shard"):
            self.assertIn(mark, seen)
        deviation = submit.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("`Accepted` with `Held` or `Halted`", "[RB-wave](RB-wave.md) step 4 or step 5",
                     "Do not send it again to move the state"):
            self.assertIn(mark, deviation)
        ready = self.step("RB-rollback.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("step 2's command reads `Accepted`", ready)
        self.assertNotIn("admitted", ready)

    def test_a_committed_rollback_proves_what_the_gate_checks_and_names_the_accepted_commands_that_keep_a_halt(self):
        # `Gate::start` returns `Accepted` for two commands before it clears a halt, and it refuses a release or
        # an authorization on more than the target's format set.
        text = " ".join((ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8").split())
        code = text.partition("## What the code does")[2].partition("### Step 1:")[0]
        for mark in ("It clears a latched halt when the gate installs it (`Gate::start`)",
                     "Two rollbacks read `Accepted` and change nothing, a latched halt included",
                     "a repeat of the installed release under the installed authorization",
                     "a rollback of an earlier color of the installed release"):
            self.assertIn(mark, code)
        submit = self.step("RB-rollback.md", 2)
        proof = submit.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("one for every digest a fresh host of the zone reports", "The authorization names this zone",
                     "the release's target digest", "a color of the release's color order",
                     "its `until_us` lies ahead of the gate's clock", "`observed_us` in `status.json`"):
            self.assertIn(mark, proof)
        deviation = submit.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("A rollback clears the halt only when the gate installs it",
                     "A repeat of the installed release under the installed authorization",
                     "a rollback of an earlier color of the installed release, read `Accepted` and change nothing",
                     "Read that halt by [RB-wave](RB-wave.md) step 5 and clear it by step 6"):
            self.assertIn(mark, deviation)
        self.assertNotIn("Only an accepted rollback clears the halt", deviation)

    def test_a_committed_rollback_halts_on_either_direction_and_reads_a_host_with_no_shard_apart_from_done(self):
        # `rollout::compatible` fails in both directions, and `Gate::color_done` reads a host that owns no shard
        # done whatever build it reports.
        compare = self.step("RB-rollback.md", 1)
        missing = compare.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("halts `digest` for a build whose format set the release lacks",
                     "`incompatible` for a build that fails `rollout::compatible` against the target in either "
                     "direction"):
            self.assertIn(mark, missing)
        self.assertNotIn("lacks or cannot read", missing)
        rollback = (ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8")
        verification = re.search(r"^\| Verification \|.*$", rollback, re.M)
        assert verification is not None
        done = verification.group().partition("; or step 1's")[0]
        for mark in ("a host of the color that owns no shard takes no restart",
                     "reads done whatever build it reports, `Gate::color_done`", "read its digest apart",
                     "one that still reports the newer artifact is not rolled back"):
            self.assertIn(mark, done)

    def test_a_committed_entry_anchors_the_command_function_its_runbook_sends_a_gate_command_through(self):
        # `ZoneLoop::command` refuses a command by itself, so a change of it reaches a rehearsed runbook that names
        # it only where the entry anchors it.
        entries, _ = rd.read_index(LIVE["files"]["runbooks_sha256"])
        senders = [e for e in entries if "`ZoneLoop::command`" in (ROOT / e["file"]).read_text(encoding="utf-8")]
        self.assertIn("RB-rollback", [e["id"] for e in senders])
        function = ("crates/kestrike/src/failover/zone_loop/deploy.rs", "pub fn command")
        self.assertEqual([e["id"] for e in senders
                          if function not in {(a["path"], a["symbol"]) for a in e["actions"]}], [])

    def test_a_committed_rollback_states_the_effect_classes_of_the_wave_steps_it_follows(self):
        # RB-rollback reaches a resume and an abandon through RB-wave; its header and its steps state their classes.
        def effect(name, number):
            return self.step(name, number).partition("**Effect:**")[2].partition("- **Precondition:**")[0].strip()
        strongest = "IRREVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED"
        self.assertEqual(effect("RB-wave.md", 7), strongest)
        self.assertEqual(effect("RB-wave.md", 6), "REVERSIBLE, HIGH-BLAST-RADIUS, TWO-PERSON-REQUIRED")
        rollback = (ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8")
        highest = re.search(r"^\| Highest effect and overlays \| (.*) \|$", rollback, re.M)
        assert highest is not None
        self.assertTrue(highest.group(1).startswith(f"{strongest} (an abandon by RB-wave step 7, which step 2's "
                                                    "`busy` deviation and step 3 reach); "), highest.group(1))
        self.assertIn("TWO-PERSON-REQUIRED for step 2 and for a resume in step 3 (RB-wave step 6)", highest.group(1))
        followed = effect("RB-rollback.md", 3)
        for mark in ("a resume (step 6) is TWO-PERSON-REQUIRED", f"an abandon (step 7) is {strongest}"):
            self.assertIn(mark, followed)
        busy = self.step("RB-rollback.md", 2).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("by an approved `Abandon` ([RB-wave](RB-wave.md) step 7: IRREVERSIBLE, TWO-PERSON-REQUIRED)",
                      busy)

    def test_a_committed_rollback_names_the_finished_wave_that_neither_holds_nor_halts_on_an_uncompared_host(self):
        # `Gate::advance` reads a color that owns no shard done ahead of the `stale` hold, and `Gate::latch` latches
        # no halt for a finished wave, so the gate's own check never reaches a host step 1 could not compare.
        compare = self.step("RB-rollback.md", 1)
        missing = compare.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        promise, _, exception = missing.partition("so no restart is admitted on the missing comparison. ")
        self.assertIn("holds the wave `stale`", promise)
        exception = exception.partition("A family fails in")[0]
        for mark in ("Where no host of the color owns a shard the gate gives no `stale` hold",
                     "the wave reads `Done` ahead of it (`Gate::advance`)",
                     "that color is also the last of the release's color order the gate gives no halt either",
                     "it latches none for a finished wave with no unreleased action (`Gate::latch`)",
                     "halts nothing", "has compared nothing for the host with no fresh report",
                     "wait for that host's fresh report and compare its set by this step before the controller "
                     "moves a host of the color outside the gate"):
            self.assertIn(mark, exception)
        seen = self.step("RB-rollback.md", 2).partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("(`Gate::color_done`), there ahead of the `stale` hold (step 1's deviation)", seen)

    def test_a_committed_rollback_proves_the_authorization_past_the_actuation_clock_of_the_tick_that_takes_it(self):
        # `Gate::start` compares `until_us` with the `now_us` of the tick's `ZoneLoop::actuate`, which lies up to one
        # tick period past the tick's start that `observed_us` prints, and a queued command waits for a deploy phase.
        submit = self.step("RB-rollback.md", 2)
        proof = submit.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        clock = proof.partition("its `until_us` lies ahead of the gate's clock")[2]
        for mark in ("That clock is the loop's at the tick's actuation (`ZoneLoop::actuate` in "
                     "`failover/zone_loop/actuate.rs`, which runs the deploy phase)",
                     "at or after the tick's start, which `observed_us` in `status.json` prints",
                     "less than one tick period (`tick_us`) past it",
                     "A queued command waits for the first tick whose actuation reads the zone view",
                     "an `until_us` that only passes the newest `observed_us` proves nothing",
                     "ahead of that `observed_us` by every tick the command can wait and one tick period more",
                     "A shorter margin can read `Refused` with `authorization`"):
            self.assertIn(mark, clock)
        self.assertNotIn("reads at each tick's start", proof)
        entries, _ = rd.read_index(LIVE["files"]["runbooks_sha256"])
        anchored = {(a["path"], a["symbol"]) for e in entries if e["id"] == "RB-rollback" for a in e["actions"]}
        self.assertIn(("crates/kestrike/src/failover/zone_loop/actuate.rs", "pub fn actuate"), anchored)

    def test_a_committed_rollback_says_a_refusal_stops_no_wave_in_flight_and_routes_its_stop(self):
        # `Gate::start` changes no gate state on a refusal and `Gate::tick` runs `Gate::advance` behind it, so a wave
        # installed before a refused rollback can admit its next restart in the refusal's own tick.
        stop = "[RB-emergency-stop](RB-emergency-stop.md)"
        text = (ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8")
        code = " ".join(text.partition("## What the code does")[2].partition("### Step 1:")[0].split())
        for mark in ("is refused before any restart toward it is admitted",
                     "a latched halt stays latched and an installed wave stays installed",
                     "A refusal stops nothing: the tick that refuses the command still runs the wave installed "
                     "before it (`Gate::tick`)",
                     "while that wave is unfinished, not halted and not held, the tick can admit its next restart",
                     f"The gate's commands carry no halt; a wave that must not go on is stopped by {stop}"):
            self.assertIn(mark, code)
        submit = self.step("RB-rollback.md", 2)
        seen = submit.partition("**Expected invariant:**")[2].partition("- **Timeout:**")[0]
        self.assertIn("reads `Refused` with `digest` or `incompatible` and the rollback admits nothing", seen)
        deviation = submit.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        refused = deviation.partition("`Refused` with `digest` or `incompatible`: **the procedure ends**. ")[2]
        refused = refused.partition("`Refused` with `busy`")[0]
        for mark in ("The rollback restarts no host; do not restart hosts by hand",
                     "No refusal of this step stops a wave that was installed before the command",
                     "that wave goes on and can admit its next restart in the tick of the refusal (`Gate::tick`)",
                     f"Stop it by {stop} where it must not go on",
                     "otherwise follow it by [RB-wave](RB-wave.md)"):
            self.assertIn(mark, refused)
        self.assertNotIn("No host restarts;", deviation)
        fails = self.step("RB-rollback.md", 1).partition("A family fails in either direction:")[2]
        self.assertIn(f"A wave in flight goes on past that end: stop it by {stop} where it must not go on",
                      fails.partition("The one exception is")[0])
        rows = {}
        for row in ("Outcome", "Verification"):
            match = re.search(rf"^\| {row} \|.*$", text, re.M)
            assert match is not None, row
            rows[row] = match.group()
        self.assertIn("the procedure ends before the rollback restarts any host", rows["Outcome"])
        self.assertIn(f"a wave already in flight goes on unless {stop} stops it", rows["Outcome"])
        self.assertIn("no host restarted toward the earlier artifact (a wave in flight before the command keeps "
                      "admitting its own restarts)", rows["Verification"])
        rehearsal = " ".join(text.partition("## Rehearsal (game day GD-13)")[2].split())
        self.assertIn("the refused command admits nothing, no host restarts toward that artifact, and the gate's "
                      "state, a latched halt and an installed wave included, stays as it was", rehearsal)

    def test_a_committed_rollback_binds_the_release_id_in_its_target_proof_and_its_authorization_refusal(self):
        # `Gate::start` refuses `authorization` for a release id the gate holds toward another digest or under
        # another descriptor, so a release that changed is sent under a new id.
        submit = self.step("RB-rollback.md", 2)
        proof = submit.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        bound = proof.partition("(step 1's list). ")[2].partition("The authorization names this zone")[0]
        for mark in ("The release id is bound to no other target or descriptor",
                     "the gate holds no restart of that id toward another digest",
                     "the installed release carries that id only where it equals this release in every field "
                     "(`Gate::start`)",
                     "a release that changed in a field, its target, configuration, policy, color order or "
                     "format list, takes a new release id",
                     "A new release id carries no evidence of the old one (`Gate::verified` reads evidence by "
                     "release id): send it for the first color of its color order",
                     "Sent for a later color it reads `Refused` with `order` while a host of an earlier color owns "
                     "a shard",
                     "its wave restarts again each host that owns a shard, the hosts the old id already moved "
                     "included"):
            self.assertIn(mark, bound)
        deviation = submit.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        named = deviation.partition("`Refused` with `authorization`, `rebuilding`, `store` or `order`:")[2]
        for mark in ("`authorization` also reads for a release id bound to another target or descriptor",
                     "the authorization itself can be in order", "send the changed release under a new release id",
                     "for the first color of its color order, since the new id carries no evidence of the old one",
                     "`order` reads where a color ahead of the command's in the release's color order is not done "
                     "under this release id (`Gate::start`): send the release for that color first"):
            self.assertIn(mark, named.partition("A rollback clears the halt only when the gate installs it")[0])
        start = self.step("RB-wave.md", 2).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("or the release id is bound to another target or descriptor", start)

    def test_a_committed_wave_and_the_gates_docs_end_a_halt_by_a_rollback_the_gate_installs(self):
        # `Gate::start` returns `Accepted` twice ahead of the line that clears a halt, so RB-wave, which RB-rollback
        # step 2 sends the operator to for that halt, and the gate's own docs name the install and not the decision.
        wave = (ROOT / rd.RUNBOOKS / "RB-wave.md").read_text(encoding="utf-8")
        code = " ".join(wave.partition("## What the code does")[2].partition("### Step 1:")[0].split())
        for mark in ("`Halted` latches until `Resume` or a `Rollback` the gate installs (`Gate::start`",
                     "a repeat of the installed release under its authorization, and a rollback of an earlier color "
                     "of it, read `Accepted` and keep the halt)"):
            self.assertIn(mark, code)
        gate_rs = (ROOT / "crates/kestrike/src/failover/rollout/gate.rs").read_text(encoding="utf-8")
        docs = " ".join(line.strip().removeprefix("///").strip() for line in gate_rs.splitlines()
                        if line.strip().startswith("///"))
        for mark in ("the state stays until `Resume` or a `Rollback` the gate installs",
                     "Once the gate installs it, it also clears a latched halt"):
            self.assertIn(mark, docs)
        for text in (code, docs):
            self.assertNotIn("an admitted `Rollback`", text)
        catalog = json.loads((ROOT / "verification/obligations.json").read_text(encoding="utf-8"))
        halts = [row["invariant"] for row in catalog["records"]
                 if row["id"] == "deploy-gate-admission-grading-and-halts"]
        self.assertEqual(len(halts), 1)
        self.assertIn("each halt input latches until a Resume that finds it cleared or a Rollback the gate installs;",
                      halts[0])
        deviation = self.step("RB-rollback.md", 2).partition("**Deviation:**")[2]
        self.assertIn("Read that halt by [RB-wave](RB-wave.md) step 5 and clear it by step 6", deviation)

    def test_a_committed_runbook_orders_a_batch_splits_own_entry_and_guards_a_hosts_rollback(self):
        start = self.step("RB-wave.md", 2).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("the `Resume` first and the `Start` after it", start)
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("`OwnEntry` with a retained `Ended` entry", "format-2 detach or force-detach",
                     "escalate to `{escalation_owner}`"):
            self.assertIn(mark, choose)
        add = self.step("RB-host-replacement.md", 3).partition("**Rollback or roll-forward:**")[2].partition(
            "- **Evidence:**")[0]
        for mark in ("set it `draining` (step 1)", "step 2", "retire it by step 4", "enrollment can give it a role"):
            self.assertIn(mark, add)
        self.assertNotIn("`status.json`", add)
        self.assertNotIn("only while", add)
        added = self.step("RB-host-replacement.md", 3).partition("**Effect:**")[2].partition("- **Precondition:**")[0]
        self.assertIn("IRREVERSIBLE", added)

    def test_a_committed_retirement_declares_the_access_of_its_host_stop_and_reads_the_stop_back(self):
        text = (ROOT / rd.RUNBOOKS / "RB-host-replacement.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", text, re.M)
        assert access is not None
        for mark in ("`{instance_control}`", "`{ec2_read_role}`", rd.TBD):
            self.assertIn(mark, access.group())
        action = self.step("RB-host-replacement.md", 4).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("aws ec2 describe-instance-status --profile {ec2_read_profile}", "--include-all-instances",
                     "HibernationOptions.Configured", "a hibernated instance keeps its processes"):
            self.assertIn(mark, action)

    def test_a_committed_host_change_proves_room_in_both_flows_and_stops_its_host_reversibly(self):
        text = (ROOT / rd.RUNBOOKS / "RB-host-replacement.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", text, re.M)
        assert access is not None
        self.assertIn("the handoff command's access", access.group())
        retire = self.step("RB-host-replacement.md", 4)
        before = retire.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("In both cases", "the replacement among them", "keeps the retirement blocked"):
            self.assertIn(mark, before)
        self.assertIn("a stop that a start undoes",
                      retire.partition("**Action:**")[2].partition("- **Expected invariant:**")[0])
        lost = retire.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("reads terminated", "[RB-blocker](RB-blocker.md)"):
            self.assertIn(mark, lost)
        slots = (ROOT / rd.RUNBOOKS / "RB-attach-slots.md").read_text(encoding="utf-8")
        row = re.search(r"^\| Required access \|.*$", slots, re.M)
        assert row is not None
        for mark in ("`{directory_file}`", "`{instance_control}`", rd.TBD):
            self.assertIn(mark, row.group())
        self.assertIn("`{directory_file}`",
                      self.step("RB-attach-slots.md", "K2").partition("**Target proof:**")[2].partition(
                          "- **Action:**")[0])
        drain = self.step("RB-handoff.md", 5).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("handoff command the controller sent has its decision read", drain)

    def test_a_committed_return_asks_for_its_shard_baseline_and_a_stop_settles_the_queue_before_its_list(self):
        text = (ROOT / rd.RUNBOOKS / "RB-zone-return.md").read_text(encoding="utf-8")
        entry = re.search(r"^\| Entry conditions \|.*$", text, re.M)
        assert entry is not None
        for mark in ("`{zone_baseline}`", "`{origin_baseline}`", rd.TBD):
            self.assertIn(mark, entry.group())
        abandon = self.step("RB-emergency-stop.md", 2)
        before = abandon.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("command the controller sent before its stop has its decision read",
                     "`ZoneLoop::command`"):
            self.assertIn(mark, before)
        self.assertIn("read the list again", abandon.partition("**Retry or reconcile:**")[2])

    def test_a_committed_handoff_names_what_releases_a_moved_shards_action_and_waits_for_it_in_a_drain(self):
        text = (ROOT / rd.RUNBOOKS / "RB-handoff.md").read_text(encoding="utf-8")
        verification = re.search(r"^\| Verification \|.*$", text, re.M)
        assert verification is not None
        released = ("a report of the former owner showed the exit `withdrawn`, `waiting` or `exited`",
                    "a new standby is enrolled")
        verify = self.step("RB-handoff.md", 4)
        for mark in released:
            self.assertIn(mark, verification.group())
            self.assertIn(mark, verify)
        ready = verify.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("never verifies", ready)
        self.assertNotIn("grades the handoff from the record and the target's report", ready)
        busy = self.step("RB-handoff.md", 2).partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        self.assertIn("`Refused` with `busy`", busy)
        for name, number in (("RB-handoff.md", 5), ("RB-host-replacement.md", 2)):
            action = self.step(name, number).partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
            self.assertIn("wait for the moved shard's new standby", action, name)

    def test_a_committed_host_change_charges_each_role_names_its_dispatch_hold_and_proves_a_volumes_origin(self):
        retire = self.capacity()
        self.assertIn("each role this list gives a host is one more attach charged against that gauge", retire)
        for mark in ("is not the shard's owner", "another partition and another color than the owner",
                     "holds no device-failure hold", "`Closed::of`", "`LiveCap`", "`KeyTaken`",
                     "closes every candidate keeps the retirement blocked", "a live verdict",
                     "aws ec2 describe-instance-status --profile {ec2_read_profile}", "`verdicts`",
                     "status checks pass"):
            self.assertIn(mark, retire)
        census = (ROOT / rd.RUNBOOKS / "RB-census.md").read_text(encoding="utf-8")
        outcome = re.search(r"^\| Outcome \|.*$", census, re.M)
        assert outcome is not None
        for mark in ("that needs only a standby keeps serving", "a fresh need", "has no serving owner until"):
            self.assertIn(mark, outcome.group())
        drain = self.step("RB-handoff.md", 5)
        again = drain.partition("**Retry or reconcile:**")[2].partition("- **Rollback or roll-forward:**")[0]
        for mark in ("names the host owner or standby", "takes the shard over", "read the zone's shard records again",
                     "keeps a draining host's standby roles while the host reports and holds its attach",
                     "Only its retirement", "ends when no shard record names the host owner"):
            self.assertIn(mark, again)
        self.assertNotIn("Until the loop enrolls another standby", again)
        held = drain.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("while the host reads `draining`", held)
        hold = "The controller's hold that keeps such handoffs unsent"
        for name, number in (("RB-handoff.md", 5), ("RB-host-replacement.md", 4)):
            before = self.step(name, number).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
            self.assertIn(hold, before, name)
            self.assertIn(rd.TBD, before.partition(hold)[2][:160], name)
        delete = self.step("RB-orphan-cleanup.md", 5)
        proof = delete.partition("**Target proof:**")[2].partition("- **Action:**")[0]
        for mark in ("the provider's audit record of the volume's `CreateVolume`", "the reconciler's principal",
                     "A matching tag and the store's silence do not show who created a volume", rd.TBD):
            self.assertIn(mark, proof)

    def test_a_committed_return_compares_before_each_batch_and_a_cap_restart_asks_for_an_idle_gate(self):
        start = self.step("RB-zone-return.md", 3)
        before = start.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        self.assertIn("repeated right before each batch", before)
        back = start.partition("**Rollback or roll-forward:**")[2].partition("- **Evidence:**")[0]
        for mark in ("keep a verified batch running", "takes the shard over"):
            self.assertIn(mark, back)
        self.assertNotIn("stop the batch's hosts; their records keep naming them", back)
        retire = self.capacity()
        for mark in ("`MIN_ERA`", "omits the host's instance"):
            self.assertIn(mark, retire)
        for mark in ("`Zone::choose`", "in the planner's order", "the planner's stuck set", "`Census::pending`",
                     "`complete`", "read from `{config}`"):
            self.assertIn(mark, retire)
        self.assertEqual(re.findall(r" (\d)\. ", retire), list("123456789"))
        change = (ROOT / rd.RUNBOOKS / "RB-host-replacement.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", change, re.M)
        assert access is not None
        self.assertIn("`{config}`", access.group())
        step = self.step("RB-host-replacement.md", 4)
        self.assertIn("(#the-capacity-proof-of-step-4)",
                      step.partition("**Precondition:**")[2].partition("- **Target proof:**")[0])
        refused = step.partition("**Deviation:**")[2].partition("- **Retry or reconcile:**")[0]
        for mark in ("The directory edit is refused", "start the old host's processes again"):
            self.assertIn(mark, refused)
        raised = self.step("RB-census.md", 3).partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("no wave is installed", "has its decision read", "discards the loop's command queue"):
            self.assertIn(mark, raised)

    def test_a_committed_return_orders_a_batch_and_a_rejected_spare_waits_for_its_receipt(self):
        start = self.step("RB-zone-return.md", 3).partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("Within a batch", "start a shard's owner first", "holds a live attach of that shard's volume"):
            self.assertIn(mark, start)
        capacity = self.capacity()
        for mark in ("Read the list again right before the edit", "nothing on this tree holds that capacity"):
            self.assertIn(mark, capacity)
        prove = self.step("RB-orphan-cleanup.md", 2).partition("**Deviation:**")[2].partition(
            "- **Retry or reconcile:**")[0]
        for mark in ("a replacement spare the loop rejected", "`Reconciler::abandon`", rd.TBD,
                     "escalate to `{escalation_owner}`"):
            self.assertIn(mark, prove)
        wave = (ROOT / rd.RUNBOOKS / "RB-wave.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", wave, re.M)
        assert access is not None
        for mark in ("each command's decision", "the gate's unreleased actions", rd.TBD):
            self.assertIn(mark, access.group())

    def test_a_committed_return_admits_a_takeover_by_an_earlier_host_and_a_stop_names_its_close_access(self):
        text = (ROOT / rd.RUNBOOKS / "RB-zone-return.md").read_text(encoding="utf-8")
        outcome = re.search(r"^\| Outcome \|.*$", text, re.M)
        assert outcome is not None
        self.assertIn("took the shard over while its owner was still down", outcome.group())
        start = self.step("RB-zone-return.md", 3)
        before = start.partition("**Precondition:**")[2].partition("- **Target proof:**")[0]
        for mark in ("active volume or generation differs from the baseline stops the return",
                     "is a takeover by a host that returned earlier"):
            self.assertIn(mark, before)
        action = start.partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        for mark in ("have no such order", "start them together in one act"):
            self.assertIn(mark, action)
        verify = self.step("RB-zone-return.md", 4).partition("**Action:**")[2].partition("- **Expected invariant:**")[0]
        self.assertIn("`takeover`", verify)
        stop = (ROOT / rd.RUNBOOKS / "RB-emergency-stop.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", stop, re.M)
        assert access is not None
        for mark in ("closes a zone and color to writable traffic", rd.TBD):
            self.assertIn(mark, access.group())

    def test_a_committed_cleanup_scopes_an_untagged_volume_and_a_paired_ended_entry_goes_to_the_registrant(self):
        cleanup = (ROOT / rd.RUNBOOKS / "RB-orphan-cleanup.md").read_text(encoding="utf-8")
        scope = re.search(r"^\| Applies to / excludes \|.*$", cleanup, re.M)
        assert scope is not None
        self.assertIn("an untagged volume that no volume record holds", scope.group().partition("Excludes")[2])
        listed = self.step("RB-orphan-cleanup.md", 1).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("is outside this runbook's scope", "Record its id", "escalate to `{escalation_owner}`"):
            self.assertIn(mark, listed)
        self.assertNotIn("is no cache volume of this system", listed)
        choose = self.step("RB-attach-slots.md", 2).partition("**Action:**")[2].partition(
            "- **Expected invariant:**")[0]
        for mark in ("whose pair the record still holds", "comes first", "an `Ended` entry with no pair", "[stall 3]"):
            self.assertIn(mark, choose)
        self.assertLess(choose.find("[stall 3]"), choose.find("[stall 2]"))
        rollback = (ROOT / rd.RUNBOOKS / "RB-rollback.md").read_text(encoding="utf-8")
        access = re.search(r"^\| Required access \|.*$", rollback, re.M)
        assert access is not None
        for mark in ("prints a build's declared format set", rd.TBD):
            self.assertIn(mark, access.group())
