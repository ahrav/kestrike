//! The library's reaping poll leaves a queue pair's submission doorbell as it stands, and the next
//! ordinary poll rings it.
//!
//! The test links the C probe [`PROBE`] with the crate's link plan, over the scripted PCI device of
//! `doorbell_tests`. The probe attaches SPDK's NVMe driver, makes one I/O queue pair that defers its
//! submission doorbell (`delay_cmd_submit`), submits one command and acts as that queue pair's
//! controller between the driver's polls. It reads the queue pair's submission tail doorbell, a
//! register of the probe's own BAR, behind the submit and behind each poll, and prints what each poll
//! took and what the doorbell then read.

use std::process::Command;
use std::string::String;
use std::vec::Vec;

const WRAPPED: [&str; 1] = ["spdk_nvme_qpair_process_completions"];

const PROBE: &str = r#"
static struct spdk_nvme_cmd *iosq;
static struct spdk_nvme_cpl *iocq;
static uint32_t io_cq_tail;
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
		iocq = (void *)(uintptr_t)cmd->dptr.prp.prp1;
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
 * The completion queue holds 256 entries and the probe posts two, so the phase stays 1.
 */
static void complete(uint16_t qid, uint32_t at, uint16_t head, uint8_t sc)
{
	struct spdk_nvme_cpl *cpl = iocq + io_cq_tail++;

	memset(cpl, 0, sizeof(*cpl));
	cpl->sqhd = head;
	cpl->sqid = qid;
	cpl->cid = iosq[at].cid;
	cpl->status.sc = sc;
	cpl->status.p = 1;
}

int main(void)
{
	struct spdk_env_opts env = {.opts_size = sizeof(env)};
	struct spdk_nvme_transport_id trid = {};
	struct spdk_nvme_ctrlr_opts opts;
	struct spdk_nvme_io_qpair_opts queue;
	struct spdk_nvme_probe_ctx *probe;
	struct spdk_nvme_detach_ctx *detach = NULL;
	struct spdk_nvme_qpair *qpair;
	struct spdk_nvme_cmd cmd = {.opc = SPDK_NVME_OPC_FLUSH, .nsid = 1};
	union spdk_nvme_cap_register cap = {.raw = 0};
	union spdk_nvme_vs_register vs = {.raw = 0};
	volatile uint32_t *tail, *head;
	uint32_t seen[5], freed[2];
	int32_t took[5];
	int rc = -EAGAIN, round, retried;
	uint16_t qid;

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
	queue.delay_cmd_submit = true;
	qpair = spdk_nvme_ctrlr_alloc_io_qpair(attached, &queue, sizeof(queue));
	if (qpair == NULL || iosq == NULL || iocq == NULL || queue.io_queue_size != 256) {
		stop("the queue pair");
	}
	qid = spdk_nvme_qpair_get_id(qpair);
	/* CAP.DSTRD is 0, so a queue's two doorbells stand 8 bytes behind the queue before it. */
	tail = (volatile uint32_t *)(void *)&bar.bytes[0x1000 + 8 * qid];
	head = tail + 1;
	if (spdk_nvme_ctrlr_cmd_io_raw(attached, qpair, &cmd, NULL, 0, done, NULL) != 0) {
		stop("the submit");
	}
	seen[0] = *tail;
	took[0] = spdk_nvme_qpair_reap_completions(qpair, 0);
	seen[1] = *tail;
	took[1] = __real_spdk_nvme_qpair_process_completions(qpair, 0);
	seen[2] = *tail;
	complete(qid, 0, 1, SPDK_NVME_SC_NAMESPACE_NOT_READY);
	took[2] = spdk_nvme_qpair_reap_completions(qpair, 0);
	seen[3] = *tail;
	freed[0] = *head;
	retried = calls;
	took[3] = __real_spdk_nvme_qpair_process_completions(qpair, 0);
	seen[4] = *tail;
	complete(qid, 1, 2, SPDK_NVME_SC_SUCCESS);
	took[4] = spdk_nvme_qpair_reap_completions(qpair, 0);
	freed[1] = *head;
	printf("tail %u behind the submit; a reap of %d leaves it at %u and a poll of %d rings it to %u; "
	       "a reap of %d that the library answers with a retry runs %d callbacks and leaves it at "
	       "%u, and a poll of %d rings it to %u; a reap of %d runs %d callbacks, %d failed; the two "
	       "reaps that took an entry leave the head at %u and %u\n",
	       seen[0], took[0], seen[1], took[1], seen[2], took[2], retried, seen[3], took[3], seen[4],
	       took[4], calls, failed, freed[0], freed[1]);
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

pub(crate) fn attached() -> &'static str {
    let (_, from) = PROBE
        .split_once("int rc = -EAGAIN, round, retried;\n\tuint16_t qid;\n")
        .unwrap();
    from.split_once("\tqid = spdk_nvme_qpair_get_id(qpair);\n")
        .unwrap()
        .0
}

fn ran() -> String {
    let source = std::format!("{}{PROBE}", crate::doorbell_tests::device());
    printed("reap_probe", &source)
}

pub(crate) fn printed(stem: &str, source: &str) -> String {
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
        crate::doorbell_tests::contained(&dir, &mut Command::new(&binary));
    for file in files {
        std::fs::remove_file(file).unwrap();
    }
    std::fs::remove_dir(&dir).unwrap();
    assert!(
        status.is_some_and(|status| status.success()),
        "the probe ended {status:?} within {:?}:\n{stdout}\n{stderr}",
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
        ran(),
        "tail 0 behind the submit; a reap of 0 leaves it at 0 and a poll of 0 rings it to 1; a reap \
         of 1 that the library answers with a retry runs 0 callbacks and leaves it at 1, and a poll \
         of 0 rings it to 2; a reap of 1 runs 1 callbacks, 0 failed; the two reaps that took an entry \
         leave the head at 1 and 2\n"
    );
}
