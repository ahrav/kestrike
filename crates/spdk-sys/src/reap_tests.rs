//! The library's reaping poll leaves a queue pair's submission doorbell as it stands, and the next
//! ordinary poll rings it.
//!
//! Each test links the C probe [`PROBE`] with the crate's link plan, over the scripted PCI device of
//! `doorbell_tests`, and runs the history its argument names. The probe attaches SPDK's NVMe driver,
//! makes one I/O queue pair that defers its submission doorbell (`delay_cmd_submit`), submits
//! commands and acts as that queue pair's controller between the driver's polls. It reads the queue
//! pair's submission tail doorbell, a register of the probe's own BAR, and prints a poll's return at
//! the steps each history names: not every submit and not every poll is read. The probe stops where the
//! library's default queue size is other than 256 entries, ahead of the size a history asks for.

use std::process::Command;
use std::string::String;
use std::vec::Vec;

const WRAPPED: [&str; 1] = ["spdk_nvme_qpair_process_completions"];

const PROBE: &str = r#"
static struct spdk_nvme_cmd *iosq;
static struct spdk_nvme_cpl *iocq;
static struct spdk_nvme_qpair *qpair;
static volatile uint32_t *tail, *head;
static uint32_t io_cq_tail, io_entries;
static uint16_t qid;
static int calls, failed;

int32_t spdk_nvme_qpair_reap_completions(struct spdk_nvme_qpair *qpair, uint32_t max);
int32_t __real_spdk_nvme_qpair_process_completions(struct spdk_nvme_qpair *qpair, uint32_t max);

static void answer(const struct spdk_nvme_cmd *cmd)
{
	struct spdk_nvme_cpl *cpl = (struct spdk_nvme_cpl *)(uintptr_t)regs->acq + cq_tail;
	struct spdk_nvme_ctrlr_data *cdata = (void *)(uintptr_t)cmd->dptr.prp.prp1;
	uint32_t result = 0;

	switch (cmd->opc) {
	case SPDK_NVME_OPC_ASYNC_EVENT_REQUEST:
		return;
	case SPDK_NVME_OPC_IDENTIFY:
		memset(cdata, 0, PAGE);
		if ((cmd->cdw10 & 0xff) == SPDK_NVME_IDENTIFY_CTRLR) {
			cdata->ctratt.bits.host_id_exhid_supported = 1;
			cdata->sqes.min = cdata->sqes.max = 6;
			cdata->cqes.min = cdata->cqes.max = 4;
		}
		break;
	case SPDK_NVME_OPC_SET_FEATURES:
		if ((cmd->cdw10 & 0xff) == SPDK_NVME_FEAT_NUMBER_OF_QUEUES) {
			result = cmd->cdw11;
		}
		break;
	case SPDK_NVME_OPC_CREATE_IO_CQ:
		/* A queue the controller creates is empty, one it creates again behind a reset among them. */
		iocq = (void *)(uintptr_t)cmd->dptr.prp.prp1;
		io_entries = cmd->cdw10_bits.create_io_q.qsize + 1;
		io_cq_tail = 0;
		break;
	case SPDK_NVME_OPC_CREATE_IO_SQ:
		iosq = (void *)(uintptr_t)cmd->dptr.prp.prp1;
		break;
	default:
		break;
	}
	memset(cpl, 0, sizeof(*cpl));
	cpl->cdw0 = result;
	cpl->sqhd = sq_head;
	cpl->cid = cmd->cid;
	cpl->status.p = phase;
	cq_tail = (cq_tail + 1) % (regs->aqa.bits.acqs + 1);
	if (cq_tail == 0) {
		phase ^= 1;
	}
}

static void step(void)
{
	union spdk_nvme_cc_register cc = {.raw = regs->cc.raw};
	union spdk_nvme_csts_register csts = {.raw = 0};
	const struct spdk_nvme_cmd *cmd;

	if (!cc.bits.en) {
		/*
		 * Disabling the controller clears every doorbell. Clearing the admin submission tail prevents
		 * command replay after a reset.
		 */
		memset(&bar.bytes[PAGE], 0, PAGE);
		regs->csts.raw = 0;
		sq_head = cq_tail = 0;
		phase = 1;
		return;
	}
	csts.bits.rdy = 1;
	if (cc.bits.shn != 0) {
		csts.bits.shst = SPDK_NVME_SHST_COMPLETE;
	}
	regs->csts.raw = csts.raw;
	while (sq_head != regs->doorbell[0].sq_tdbl) {
		cmd = (const struct spdk_nvme_cmd *)(uintptr_t)regs->asq + sq_head;
		sq_head = (sq_head + 1) % (regs->aqa.bits.asqs + 1);
		answer(cmd);
	}
}

/* Each wait of the library polls through this call, so the controller answers its admin queue first. */
int32_t __wrap_spdk_nvme_qpair_process_completions(struct spdk_nvme_qpair *qpair, uint32_t max)
{
	step();
	return __real_spdk_nvme_qpair_process_completions(qpair, max);
}

static void attach(void *ctx, const struct spdk_nvme_transport_id *trid,
		   struct spdk_nvme_ctrlr *ctrlr, const struct spdk_nvme_ctrlr_opts *opts)
{
	(void)ctx;
	(void)trid;
	(void)opts;
	attached = ctrlr;
}

static void done(void *context, const struct spdk_nvme_cpl *cpl)
{
	(void)context;
	calls++;
	failed += spdk_nvme_cpl_is_error(cpl);
}

/*
 * The I/O queue pair's controller answers the command at entry `at` of the submission queue with the
 * status code `sc` of the generic type and DNR clear, and names `head` as its submission queue head.
 * Each history posts fewer entries than its completion queue holds, so the phase stays 1.
 */
static void complete(uint32_t at, uint16_t head, uint8_t sc)
{
	struct spdk_nvme_cpl *cpl = iocq + io_cq_tail++;

	memset(cpl, 0, sizeof(*cpl));
	cpl->sqhd = head;
	cpl->sqid = qid;
	cpl->cid = iosq[at].cid;
	cpl->status.sc = sc;
	cpl->status.p = 1;
}

static void submit(void)
{
	struct spdk_nvme_cmd cmd = {.opc = SPDK_NVME_OPC_FLUSH, .nsid = 1};

	if (spdk_nvme_ctrlr_cmd_io_raw(attached, qpair, &cmd, NULL, 0, done, NULL) != 0) {
		stop("the submit");
	}
}

static void unlimited(void)
{
	uint32_t seen[5], freed[2];
	int32_t took[5];
	int retried;

	submit();
	seen[0] = *tail;
	took[0] = spdk_nvme_qpair_reap_completions(qpair, 0);
	seen[1] = *tail;
	took[1] = __real_spdk_nvme_qpair_process_completions(qpair, 0);
	seen[2] = *tail;
	complete(0, 1, SPDK_NVME_SC_NAMESPACE_NOT_READY);
	took[2] = spdk_nvme_qpair_reap_completions(qpair, 0);
	seen[3] = *tail;
	freed[0] = *head;
	retried = calls;
	took[3] = __real_spdk_nvme_qpair_process_completions(qpair, 0);
	seen[4] = *tail;
	complete(1, 2, SPDK_NVME_SC_SUCCESS);
	took[4] = spdk_nvme_qpair_reap_completions(qpair, 0);
	freed[1] = *head;
	printf("tail %u behind the submit; a reap of %d leaves it at %u and a poll of %d rings it to %u; "
	       "a reap of %d that the library answers with a retry runs %d callbacks and leaves it at "
	       "%u, and a poll of %d rings it to %u; a reap of %d runs %d callbacks, %d failed; the two "
	       "reaps that took an entry leave the head at %u and %u\n",
	       seen[0], took[0], seen[1], took[1], seen[2], took[2], retried, seen[3], took[3], seen[4],
	       took[4], calls, failed, freed[0], freed[1]);
}

static void limited(void)
{
	uint32_t seen[7];
	int32_t took[7];
	int ran[3];

	submit();
	seen[0] = *tail;
	took[0] = __real_spdk_nvme_qpair_process_completions(qpair, 1);
	seen[1] = *tail;
	complete(0, 1, SPDK_NVME_SC_SUCCESS);
	submit();
	took[1] = spdk_nvme_qpair_reap_completions(qpair, 1);
	ran[0] = calls;
	seen[2] = *tail;
	submit();
	took[2] = __real_spdk_nvme_qpair_process_completions(qpair, 1);
	seen[3] = *tail;
	complete(1, 3, SPDK_NVME_SC_SUCCESS);
	complete(2, 3, SPDK_NVME_SC_SUCCESS);
	submit();
	took[3] = spdk_nvme_qpair_reap_completions(qpair, 1);
	ran[1] = calls;
	seen[4] = *tail;
	took[4] = spdk_nvme_qpair_reap_completions(qpair, 1);
	ran[2] = calls;
	seen[5] = *tail;
	took[5] = __real_spdk_nvme_qpair_process_completions(qpair, 1);
	seen[6] = *tail;
	complete(3, 4, SPDK_NVME_SC_SUCCESS);
	took[6] = spdk_nvme_qpair_reap_completions(qpair, 1);
	printf("tail %u behind the first submit and a poll of %d rings it to %u; beside a second "
	       "command a reap of %d brings the callbacks to %d and leaves it at %u, and beside a third "
	       "a poll of %d rings it to %u; with two completions ready beside a fourth command a reap "
	       "of %d brings the callbacks to %d and leaves it at %u, the next reap of %d brings them to "
	       "%d and leaves it at %u, and a poll of %d rings it to %u; a reap of %d ends the fourth "
	       "command: %d callbacks, %d failed\n",
	       seen[0], took[0], seen[1], took[1], ran[0], seen[2], took[2], seen[3], took[3], ran[1],
	       seen[4], took[4], ran[2], seen[5], took[5], seen[6], took[6], calls, failed);
}

static void queued(void)
{
	uint32_t seen[4];
	int32_t took[3];
	int at, ran, round;

	for (at = 0; at < 7; at++) {
		submit();
	}
	seen[0] = *tail;
	took[0] = __real_spdk_nvme_qpair_process_completions(qpair, 1);
	seen[1] = *tail;
	complete(0, 6, SPDK_NVME_SC_SUCCESS);
	took[1] = spdk_nvme_qpair_reap_completions(qpair, 1);
	ran = calls;
	seen[2] = *tail;
	took[2] = __real_spdk_nvme_qpair_process_completions(qpair, 1);
	seen[3] = *tail;
	for (at = 1; at < 7; at++) {
		complete(at, 7, SPDK_NVME_SC_SUCCESS);
	}
	for (round = 0; round < ROUNDS && calls < 7; round++) {
		spdk_nvme_qpair_reap_completions(qpair, 0);
	}
	printf("tail %u behind seven submits and a poll of %d rings it to %u, the commands the queue pair "
	       "holds at a time; a reap of %d brings the callbacks to %d, writes the request the library "
	       "had queued and leaves it at %u, and a poll of %d rings it to %u; reaps of the six other "
	       "answers end the rest: %d callbacks, %d failed\n",
	       seen[0], took[0], seen[1], took[1], ran, seen[2], took[2], seen[3], calls, failed);
}

static void failed_controller(void)
{
	uint32_t seen[2];
	int32_t took[3];

	spdk_nvme_ctrlr_fail(attached);
	took[0] = spdk_nvme_qpair_reap_completions(qpair, 1);
	if (spdk_nvme_ctrlr_reset(attached) != 0) {
		stop("the reset");
	}
	submit();
	seen[0] = *tail;
	took[1] = __real_spdk_nvme_qpair_process_completions(qpair, 1);
	seen[1] = *tail;
	complete(0, 1, SPDK_NVME_SC_SUCCESS);
	took[2] = spdk_nvme_qpair_reap_completions(qpair, 1);
	printf("a reap of %d on the failed controller; behind its reset, tail %u behind the submit and "
	       "a poll of %d rings it to %u; a reap of %d runs %d callbacks, %d failed\n",
	       took[0], seen[0], took[1], seen[1], took[2], calls, failed);
}

static const struct {
	const char *name;
	uint32_t entries;
	void (*run)(void);
} HISTORIES[] = {
	{"unlimited", 256, unlimited},
	{"limited", 256, limited},
	{"queued", 8, queued},
	{"failed", 256, failed_controller},
};

int main(int argc, char **argv)
{
	struct spdk_env_opts env = {.opts_size = sizeof(env)};
	struct spdk_nvme_transport_id trid = {};
	struct spdk_nvme_ctrlr_opts opts;
	struct spdk_nvme_io_qpair_opts queue;
	struct spdk_nvme_probe_ctx *probe;
	struct spdk_nvme_detach_ctx *detach = NULL;
	union spdk_nvme_cap_register cap = {.raw = 0};
	union spdk_nvme_vs_register vs = {.raw = 0};
	const char *name = argc == 2 ? argv[1] : "";
	size_t history = 0;
	int rc = -EAGAIN, round;

	while (history < sizeof(HISTORIES) / sizeof(*HISTORIES) &&
	       strcmp(name, HISTORIES[history].name) != 0) {
		history++;
	}
	if (history == sizeof(HISTORIES) / sizeof(*HISTORIES)) {
		stop("its argument");
	}
	spdk_env_opts_init(&env);
	env.name = "spdk-sys-reap";
	env.no_pci = true;
	env.no_huge = true;
	env.mem_size = 64;
	env.shm_id = -1;
	if (spdk_env_init(&env) != 0) {
		stop("the environment");
	}
	cap.bits.mqes = 255;
	cap.bits.cqr = 1;
	cap.bits.to = 20;
	cap.bits.css = SPDK_NVME_CAP_CSS_NVM;
	regs->cap.raw = cap.raw;
	vs.bits.mjr = 1;
	vs.bits.mnr = 4;
	regs->vs.raw = vs.raw;
	device.addr.domain = getpid();
	spdk_pci_register_device_provider(&provider);
	if (spdk_pci_hook_device(spdk_pci_nvme_get_driver(), &device) != 0) {
		stop("the hook of the device");
	}
	spdk_nvme_trid_populate_transport(&trid, SPDK_NVME_TRANSPORT_PCIE);
	if (spdk_pci_addr_fmt(trid.traddr, sizeof(trid.traddr), &device.addr) != 0) {
		stop("the device's address");
	}
	spdk_nvme_ctrlr_get_default_ctrlr_opts(&opts, sizeof(opts));
	memcpy(opts.extended_host_id, HOST, sizeof(HOST));
	probe = spdk_nvme_connect_async(&trid, &opts, attach);
	if (probe == NULL) {
		stop("the connect");
	}
	for (round = 0; round < ROUNDS && rc == -EAGAIN; round++) {
		rc = spdk_nvme_probe_poll_async(probe);
		step();
	}
	if (rc != 0 || attached == NULL) {
		stop("the attach");
	}
	spdk_nvme_ctrlr_get_default_io_qpair_opts(attached, &queue, sizeof(queue));
	if (queue.io_queue_size != 256) {
		stop("the default queue size");
	}
	queue.delay_cmd_submit = true;
	queue.io_queue_size = HISTORIES[history].entries;
	qpair = spdk_nvme_ctrlr_alloc_io_qpair(attached, &queue, sizeof(queue));
	if (qpair == NULL || iosq == NULL || iocq == NULL || io_entries != queue.io_queue_size) {
		stop("the queue pair");
	}
	qid = spdk_nvme_qpair_get_id(qpair);
	/* CAP.DSTRD is 0, so a queue's two doorbells stand 8 bytes behind the queue before it. */
	tail = (volatile uint32_t *)(void *)&bar.bytes[0x1000 + 8 * qid];
	head = tail + 1;
	HISTORIES[history].run();
	if (spdk_nvme_ctrlr_free_io_qpair(qpair) != 0) {
		stop("the queue pair's end");
	}
	if (spdk_nvme_detach_async(attached, &detach) != 0 || detach == NULL) {
		stop("the detach");
	}
	for (rc = -EAGAIN, round = 0; round < ROUNDS && rc == -EAGAIN; round++) {
		rc = spdk_nvme_detach_poll_async(detach);
		step();
	}
	if (rc != 0) {
		stop("the detach's end");
	}
	spdk_pci_unhook_device(&device);
	return 0;
}
"#;

pub(crate) fn controller() -> &'static str {
    PROBE
        .split_once("/*\n * The I/O queue pair's controller")
        .unwrap()
        .0
}

/// The statements of the probe's `main` from the environment's start to the made queue pair, for a probe
/// that runs no history of this file. Its queue pair takes the library's default size, and the probe stops
/// unless that size is 256 entries: the line that asks for a history's queue size is left out, and the test
/// of the made queue against the size asked gives way to that stop. The probe's own stop on another default
/// stands in these statements as well, ahead of the queue pair's allocation.
pub(crate) fn attached() -> String {
    let (_, from) = PROBE
        .split_once("\t\tstop(\"its argument\");\n\t}\n")
        .unwrap();
    let (attach, _) = from
        .split_once("\tqid = spdk_nvme_qpair_get_id(qpair);\n")
        .unwrap();
    let asked = "\tqueue.io_queue_size = HISTORIES[history].entries;\n";
    let made = "io_entries != queue.io_queue_size";
    for part in [asked, made] {
        assert_eq!(attach.matches(part).count(), 1, "{part}");
    }
    attach
        .replace(asked, "")
        .replace(made, "queue.io_queue_size != 256")
}

fn ran(history: &str) -> String {
    let source = std::format!("{}{PROBE}", crate::doorbell_tests::device());
    run("reap_probe", &source, &[history])
}

pub(crate) fn printed(stem: &str, source: &str) -> String {
    run(stem, source, &[])
}

/// Builds the probe `source` under the name `stem`, runs it with `arguments` and returns what it printed.
fn run(stem: &str, source: &str, arguments: &[&str]) -> String {
    let dir = crate::generators_tests::scratch(stem);
    let files = ["c", "o"].map(|kind| dir.join(stem).with_extension(kind));
    let files = files
        .into_iter()
        .chain([dir.join(stem), dir.join("stub.rs")]);
    let flags = crate::generated_tests::install_answers().cflags;
    let wrapped: Vec<&str> = crate::doorbell_tests::WRAPPED
        .into_iter()
        .chain(WRAPPED)
        .collect();
    let binary = crate::registry_tests::compiled_probe(&dir, stem, source, &flags, &wrapped);
    let (status, stdout, stderr) =
        crate::doorbell_tests::contained(&dir, Command::new(&binary).args(arguments));
    for file in files {
        std::fs::remove_file(file).unwrap();
    }
    std::fs::remove_dir(&dir).unwrap();
    assert!(
        status.is_some_and(|status| status.success()),
        "the probe {stem} with {arguments:?} ended {status:?} within {:?}:\n{stdout}\n{stderr}",
        crate::sigbus_tests::BOUND
    );
    stdout
}

/// A submit on a queue pair that defers its doorbell leaves the tail doorbell at 0. A reaping poll
/// takes nothing and leaves it there, and the ordinary poll behind it rings it to 1, the one entry.
/// The controller then answers the command with Namespace Not Ready, which the library retries: the
/// reaping poll takes that completion, runs no callback, writes the command again and leaves the
/// doorbell at 1, and the ordinary poll behind it rings it to 2. The controller's second answer ends
/// the command, and a reaping poll takes it and runs the callback once, with no error. A reaping poll
/// that rang would show 1 behind the first reap and 2 behind the retry.
#[test]
fn a_reaping_poll_rings_no_submission_doorbell_and_the_next_ordinary_poll_rings() {
    assert_eq!(
        ran("unlimited"),
        "tail 0 behind the submit; a reap of 0 leaves it at 0 and a poll of 0 rings it to 1; a reap \
         of 1 that the library answers with a retry runs 0 callbacks and leaves it at 1, and a poll \
         of 0 rings it to 2; a reap of 1 runs 1 callbacks, 0 failed; the two reaps that took an entry \
         leave the head at 1 and 2\n"
    );
}

/// Each poll uses a completion limit of 1. `nvme_pcie_ctrlr_create_io_qpair` uses `spdk_zmalloc`, so
/// `reap_only` starts clear. Before any reap, the first ordinary poll advances the doorbell to 1. The
/// controller completes the first command. The probe writes a second command before the first
/// reaping poll. That poll takes the completion, runs its callback and leaves the doorbell at 1 with
/// the second command pending. The probe writes a third command, and the ordinary poll advances the
/// doorbell to 3. The controller completes the second and third commands, and the probe writes a
/// fourth. Each of the next two reaping polls takes one completion and leaves the doorbell at 3. The
/// ordinary poll advances the doorbell to 4. The final reaping poll takes the fourth completion. All
/// four callbacks report success.
#[test]
fn a_reaping_poll_at_limit_one_takes_one_completion_and_rings_no_command_written_beside_it() {
    assert_eq!(
        ran("limited"),
        "tail 0 behind the first submit and a poll of 0 rings it to 1; beside a second command a \
         reap of 1 brings the callbacks to 1 and leaves it at 1, and beside a third a poll of 0 \
         rings it to 3; with two completions ready beside a fourth command a reap of 1 brings the \
         callbacks to 2 and leaves it at 3, the next reap of 1 brings them to 3 and leaves it at \
         3, and a poll of 0 rings it to 4; a reap of 1 ends the fourth command: 4 callbacks, 0 \
         failed\n"
    );
}

/// A reaping poll that writes a request from the library's own queue leaves it unrung. A queue pair of 8
/// entries holds 6 commands at a time, so the library writes six of seven submits and queues the seventh, and
/// the ordinary poll rings the doorbell to 6. The controller answers the first command. A reaping poll at
/// limit 1 takes that completion, runs its callback and writes the queued request with the doorbell left at
/// 6, and the ordinary poll behind it rings it to 7. Reaping polls of the six other answers end the rest.
#[test]
fn a_reaping_poll_leaves_a_queued_request_it_writes_unrung() {
    assert_eq!(
        ran("queued"),
        "tail 0 behind seven submits and a poll of 0 rings it to 6, the commands the queue pair \
         holds at a time; a reap of 1 brings the callbacks to 1, writes the request the library \
         had queued and leaves it at 6, and a poll of 0 rings it to 7; reaps of the six other \
         answers end the rest: 7 callbacks, 0 failed\n"
    );
}

/// Behind a reaping poll that returned an error, the ordinary poll rings a command written since. The probe
/// fails the controller, and a reaping poll at limit 1 of its queue pair returns `-ENXIO`, -6. The probe
/// resets the controller and submits a command on the same queue pair: the doorbell reads 0, the ordinary
/// poll rings it to 1, and a reaping poll takes the command's completion and runs its callback, with no error.
/// The reset stands between the failed reaping poll and the ordinary poll, so the case does not tell a library
/// that clears `reap_only` at the reset from one that clears it where the poll fails.
#[test]
fn an_ordinary_poll_rings_behind_a_reaping_poll_that_returned_an_error() {
    assert_eq!(
        ran("failed"),
        "a reap of -6 on the failed controller; behind its reset, tail 0 behind the submit and a \
         poll of 0 rings it to 1; a reap of 1 runs 1 callbacks, 0 failed\n"
    );
}
