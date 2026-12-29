//! These tests run a C probe that attaches SPDK's NVMe driver to a scripted controller whose
//! initialization or I/O queue pair creation fails, or that the driver finds ready: enabled, or with
//! `CC.EN` at 0 behind a disable that is still under way.

use std::process::Command;
use std::string::String;
use std::vec::Vec;

const WRAPPED: [&str; 6] = [
    "calloc",
    "spdk_free",
    "spdk_get_ticks",
    "spdk_get_ticks_hz",
    "spdk_nvme_qpair_process_completions",
    "usleep",
];

const PROBE: &str = r#"
enum script {
	SILENT,
	UNSTOPPED,
	DISABLED,
	LATE,
	UNREADY,
	AHEAD,
	QUEUE,
	REFAILED,
	REFAILED_SYNC,
	DIRECT,
	RESET,
	EARLY,
	WITHHELD,
	READY,
	FOUND,
	DISABLING
};

#define RESET_FAILS (script == REFAILED || script == REFAILED_SYNC)
#define QUEUES (script == QUEUE || script == DIRECT || script == RESET || script == EARLY)

#define EARLIER 0x5a5a5000

/* The scripts whose controller the driver finds with CSTS.RDY at 1: enabled, or with CC.EN at 0 already. */
#define FOUND_READY (script == FOUND || script == DISABLING)

/* The rounds for which those scripts keep CSTS.RDY at 1 behind the first read of CC.EN = 0. */
#define HOLD 100

static enum script script;
static uint64_t now, cleared, stopped, disabled;
static int ahead_addresses, ahead_enables, ahead_commands, sent;
static int refail, held;
static void *given[3];
static int ring_frees, frees_enabled, unmaps, detaches;
static int creates, queue_frees, queue_frees_enabled, failing;

uint64_t spdk_nvme_kept_ctrlr_count(void) __attribute__((weak));
void __real_spdk_free(void *buffer);
void *__real_calloc(size_t count, size_t size);
int32_t __real_spdk_nvme_qpair_process_completions(struct spdk_nvme_qpair *qpair, uint32_t max);

static int unmap_counted(struct spdk_pci_device *dev, uint32_t index, void *address)
{
	(void)dev;
	(void)index;
	(void)address;
	unmaps++;
	return 0;
}

static void detach_counted(struct spdk_pci_device *dev)
{
	(void)dev;
	detaches++;
}

static int enabled_or_ready(void)
{
	union spdk_nvme_cc_register cc = {.raw = regs->cc.raw};
	union spdk_nvme_csts_register csts = {.raw = regs->csts.raw};

	return cc.bits.en || csts.bits.rdy;
}

static void answer(const struct spdk_nvme_cmd *cmd)
{
	struct spdk_nvme_cpl *cpl = (struct spdk_nvme_cpl *)(uintptr_t)regs->acq + cq_tail;
	struct spdk_nvme_ctrlr_data *cdata = (void *)(uintptr_t)cmd->dptr.prp.prp1;
	uint32_t result = 0;
	int failed = 0;

	switch (cmd->opc) {
	case SPDK_NVME_OPC_ASYNC_EVENT_REQUEST:
		return;
	case SPDK_NVME_OPC_IDENTIFY:
		if (script == UNSTOPPED || script == DISABLED || script == LATE ||
		    (RESET_FAILS && refail)) {
			failed = 1;
			break;
		}
		memset(cdata, 0, PAGE);
		if ((cmd->cdw10 & 0xff) == SPDK_NVME_IDENTIFY_CTRLR) {
			cdata->ctratt.bits.host_id_exhid_supported = 1;
			cdata->sqes.min = cdata->sqes.max = 6;
			cdata->cqes.min = cdata->cqes.max = 4;
		}
		break;
	case SPDK_NVME_OPC_SET_FEATURES:
		if (script == WITHHELD && (cmd->cdw10 & 0xff) == SPDK_NVME_FEAT_HOST_IDENTIFIER) {
			return;
		}
		if ((cmd->cdw10 & 0xff) == SPDK_NVME_FEAT_NUMBER_OF_QUEUES) {
			result = cmd->cdw11;
		}
		break;
	case SPDK_NVME_OPC_CREATE_IO_CQ:
		creates++;
		given[2] = (void *)(uintptr_t)cmd->dptr.prp.prp1;
		break;
	case SPDK_NVME_OPC_CREATE_IO_SQ:
		failed = script != EARLY;
		break;
	case SPDK_NVME_OPC_DELETE_IO_SQ:
	case SPDK_NVME_OPC_DELETE_IO_CQ:
		failed = 1;
		break;
	default:
		break;
	}
	memset(cpl, 0, sizeof(*cpl));
	cpl->cdw0 = result;
	cpl->sqhd = sq_head;
	cpl->cid = cmd->cid;
	cpl->status.sc = failed ? SPDK_NVME_SC_INVALID_FIELD : SPDK_NVME_SC_SUCCESS;
	cpl->status.dnr = failed;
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

	now++;
	if (FOUND_READY && disabled == 0) {
		/* Until CSTS.RDY reads 0 the driver owes the controller no queue address, no enable and no
		 * command. The DISABLING script's controller has CC.EN at 0 from its start, so each 1 read
		 * here is an enable ahead of that 0. */
		ahead_addresses |= regs->asq != EARLIER || regs->acq != EARLIER;
		ahead_commands |= regs->doorbell[0].sq_tdbl != 0;
		if (cc.bits.en) {
			ahead_enables |= stopped != 0 || script == DISABLING;
			return;
		}
		if (stopped == 0) {
			stopped = now;
		}
		if (now - stopped >= HOLD) {
			regs->csts.raw = 0;
			disabled = now;
		}
		return;
	}
	if (!cc.bits.en) {
		if (cleared == 0 && given[0] != NULL) {
			cleared = now;
		}
		if (script == DISABLED || QUEUES || (RESET_FAILS && !held) ||
		    (script == LATE && cleared != 0 && now - cleared >= 15000)) {
			regs->csts.raw = 0;
			regs->doorbell[0].sq_tdbl = 0;
			regs->doorbell[0].cq_hdbl = 0;
			sq_head = cq_tail = 0;
			phase = 1;
		}
		return;
	}
	if (cc.bits.shn != 0 && script == DISABLED) {
		regs->cc.raw = 0;
		regs->csts.raw = 0;
		return;
	}
	if (script != AHEAD && given[0] == NULL) {
		given[0] = (void *)(uintptr_t)regs->asq;
		given[1] = (void *)(uintptr_t)regs->acq;
	}
	if (script == UNREADY) {
		return;
	}
	csts.bits.rdy = 1;
	if (cc.bits.shn != 0 && script != UNSTOPPED) {
		csts.bits.shst = SPDK_NVME_SHST_COMPLETE;
	}
	regs->csts.raw = csts.raw;
	if (script == AHEAD || script == SILENT) {
		return;
	}
	while (sq_head != regs->doorbell[0].sq_tdbl) {
		cmd = (const struct spdk_nvme_cmd *)(uintptr_t)regs->asq + sq_head;
		sq_head = (sq_head + 1) % (regs->aqa.bits.asqs + 1);
		sent++;
		answer(cmd);
	}
}

void __wrap_spdk_free(void *buffer)
{
	unsigned int index;

	for (index = 0; buffer != NULL && index < 2; index++) {
		if (buffer == given[index]) {
			ring_frees++;
			frees_enabled += enabled_or_ready();
		}
	}
	if (buffer != NULL && buffer == given[2]) {
		queue_frees++;
		queue_frees_enabled += enabled_or_ready();
	}
	__real_spdk_free(buffer);
}

void *__wrap_calloc(size_t count, size_t size)
{
	if (failing) {
		failing = 0;
		errno = ENOMEM;
		return NULL;
	}
	return __real_calloc(count, size);
}

uint64_t __wrap_spdk_get_ticks(void)
{
	return now;
}

uint64_t __wrap_spdk_get_ticks_hz(void)
{
	return 1000;
}

int __wrap_usleep(useconds_t microseconds)
{
	(void)microseconds;
	return 0;
}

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

static void early(void)
{
	int at_refusal, connected;

	failing = 1;
	if (spdk_nvme_ctrlr_alloc_io_qpair(attached, NULL, 0) != NULL || failing) {
		stop("the refusal of its queue pair ahead of its Create");
	}
	at_refusal = creates;
	connected = spdk_nvme_ctrlr_alloc_io_qpair(attached, NULL, 0) != NULL;
	printf("queue pair refused ahead of its Create: %d Create I/O CQ commands at the refusal, the "
	       "retry %s, %d in all\n",
	       at_refusal, connected ? "connected" : "refused", creates);
}

static void queue(void)
{
	int at_refusal, round;

	if (attached == NULL) {
		stop("the attach");
	}
	if (script == EARLY) {
		early();
		return;
	}
	if (spdk_nvme_ctrlr_alloc_io_qpair(attached, NULL, 0) != NULL || given[2] == NULL) {
		stop("the refusal of its queue pair");
	}
	at_refusal = queue_frees;
	if (script == RESET && spdk_nvme_ctrlr_reset(attached) != 0) {
		stop("the reset");
	}
	if (script == QUEUE) {
		if (spdk_nvme_ctrlr_disconnect(attached) != 0) {
			stop("the disconnect");
		}
		for (round = 0; round < ROUNDS && enabled_or_ready(); round++) {
			spdk_nvme_ctrlr_process_admin_completions(attached);
		}
	}
	if (enabled_or_ready() != (script != QUEUE) || spdk_nvme_detach(attached) != 0) {
		stop("the registers ahead of the detach, or the detach");
	}
	printf("queue pair refused: %d Create I/O CQ commands, %d frees of its completion ring at the "
	       "refusal, %d behind the detach, %d while enabled or ready, %d admin ring frees, %d while "
	       "enabled or ready\n",
	       creates, at_refusal, queue_frees, queue_frees_enabled, ring_frees, frees_enabled);
}

static void refailed(void)
{
	struct spdk_nvme_detach_ctx *detach = NULL;
	int rc = -EAGAIN, round;

	if (attached == NULL) {
		stop("the attach");
	}
	if (script != READY) {
		refail = 1;
		if (spdk_nvme_ctrlr_reset(attached) == 0) {
			stop("a reset that succeeded");
		}
	}
	held = 1;
	if (given[0] != (void *)(uintptr_t)regs->asq || given[1] != (void *)(uintptr_t)regs->acq ||
	    !enabled_or_ready()) {
		stop("a reset that left other admin queue addresses or a disabled controller");
	}
	if (script == REFAILED_SYNC) {
		rc = spdk_nvme_detach(attached);
	} else if (spdk_nvme_detach_async(attached, &detach) != 0 || detach == NULL) {
		stop("the detach");
	}
	for (round = 0; round < ROUNDS && rc == -EAGAIN; round++) {
		rc = spdk_nvme_detach_poll_async(detach);
		step();
	}
	printf("detach behind a %s: result %d, kept %ld, %d ring frees, %d while enabled or "
	       "ready, %d unmaps, %d detaches\n",
	       script == READY ? "ready attach" : "failed reset", rc,
	       spdk_nvme_kept_ctrlr_count ? (long)spdk_nvme_kept_ctrlr_count() : -1L, ring_frees,
	       frees_enabled, unmaps, detaches);
}

static void found(void)
{
	if (attached == NULL || stopped == 0 || disabled - stopped != HOLD) {
		stop("the attach, or the disable of the controller found enabled");
	}
	printf("controller found %s: CSTS.RDY read 1 for %d rounds behind CC.EN = 0; ahead of its 0: "
	       "%d queue addresses, %d enables, %d commands; behind it: ASQ %s, CC.EN %d, %s\n",
	       script == FOUND ? "enabled" : "with CC.EN at 0", HOLD, ahead_addresses, ahead_enables,
	       ahead_commands,
	       regs->asq == EARLIER ? "unwritten" : "written", (int)regs->cc.bits.en,
	       sent > 0 ? "commands answered" : "no command");
}

int main(int argc, char **argv)
{
	static const char *const NAMES[] = {"silent", "unstopped", "disabled", "late",
					    "unready", "ahead", "queue", "refailed",
					    "refailed-sync", "direct", "reset", "early",
					    "withheld", "ready", "found", "disabling"};
	struct spdk_env_opts env = {.opts_size = sizeof(env)};
	struct spdk_nvme_transport_id trid = {};
	struct spdk_nvme_ctrlr_opts opts;
	struct spdk_nvme_probe_ctx *probe;
	union spdk_nvme_cap_register cap = {.raw = 0};
	union spdk_nvme_cc_register cc = {.raw = 0};
	union spdk_nvme_csts_register csts = {.raw = 0};
	union spdk_nvme_vs_register vs = {.raw = 0};
	int rc = -EAGAIN, round;

	for (round = 0; round < 16 && (argc != 2 || strcmp(argv[1], NAMES[round]) != 0); round++) {
	}
	if (round == 16) {
		stop("its argument");
	}
	script = round;
	spdk_env_opts_init(&env);
	env.name = "spdk-sys-kept";
	env.no_pci = true;
	env.no_huge = true;
	env.mem_size = 64;
	env.shm_id = -1;
	if (spdk_env_init(&env) != 0) {
		stop("the environment");
	}
	cap.bits.mqes = 255;
	cap.bits.cqr = 1;
	cap.bits.to = 40;
	cap.bits.css = SPDK_NVME_CAP_CSS_NVM;
	regs->cap.raw = cap.raw;
	vs.bits.mjr = 1;
	vs.bits.mnr = 4;
	regs->vs.raw = vs.raw;
	phase = 1;
	if (script == AHEAD || FOUND_READY) {
		cc.bits.en = script != DISABLING;
		csts.bits.rdy = 1;
		regs->cc.raw = cc.raw;
		regs->csts.raw = csts.raw;
		regs->asq = regs->acq = EARLIER;
	}
	device.unmap_bar = unmap_counted;
	provider.detach_cb = detach_counted;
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
	opts.admin_timeout_ms = 1000;
	if (script == EARLY) {
		opts.num_io_queues = 1;
	}
	probe = spdk_nvme_connect_async(&trid, &opts, attach);
	if (probe == NULL) {
		stop("the connect");
	}
	for (round = 0; round < ROUNDS && rc == -EAGAIN; round++) {
		rc = spdk_nvme_probe_poll_async(probe);
		step();
	}
	if (rc != 0) {
		stop("the connect's end");
	}
	if (FOUND_READY) {
		found();
		return 0;
	}
	if (RESET_FAILS || script == READY) {
		refailed();
		return 0;
	}
	if (QUEUES) {
		queue();
		return 0;
	}
	if (attached != NULL) {
		stop("an attach");
	}
	cc.raw = regs->cc.raw;
	csts.raw = regs->csts.raw;
	printf("connect refused: kept %ld, %d ring frees, %d while enabled or ready, %d unmaps, %d "
	       "detaches, ASQ %s, CC.EN %d, CSTS.RDY %d\n",
	       spdk_nvme_kept_ctrlr_count ? (long)spdk_nvme_kept_ctrlr_count() : -1L, ring_frees,
	       frees_enabled, unmaps, detaches, regs->asq == EARLIER ? "unwritten" : "written",
	       (int)cc.bits.en, (int)csts.bits.rdy);
	return 0;
}
"#;

fn ran(script: &str) -> String {
    let dir = crate::generators_tests::scratch(&std::format!("kept-{script}"));
    let files =
        ["kept_probe.c", "kept_probe.o", "kept_probe", "stub.rs"].map(|name| dir.join(name));
    let flags = crate::generated_tests::install_answers().cflags;
    let source = std::format!("{}{PROBE}", crate::doorbell_tests::device());
    let wrapped: Vec<&str> = crate::doorbell_tests::WRAPPED
        .into_iter()
        .chain(WRAPPED)
        .collect();
    let binary =
        crate::registry_tests::compiled_probe(&dir, "kept_probe", &source, &flags, &wrapped);
    let mut command = Command::new(&binary);
    command.arg(script);
    let (status, stdout, stderr) = crate::doorbell_tests::contained(&dir, &mut command);
    for file in &files {
        std::fs::remove_file(file).unwrap();
    }
    std::fs::remove_dir(&dir).unwrap();
    assert!(
        status.is_some_and(|status| status.success()),
        "the probe with the argument {script:?} ended {status:?} within {:?}:\n{stdout}\n{stderr}",
        crate::sigbus_tests::BOUND
    );
    stdout
}

const KEPT: &str = "connect refused: kept 1, 0 ring frees, 0 while enabled or ready, 0 unmaps, 0 \
                    detaches, ASQ written, CC.EN 0, CSTS.RDY 1\n";

#[test]
fn a_controller_that_answers_no_command_is_kept_with_its_admin_queue_rings_and_its_device() {
    assert_eq!(ran("silent"), KEPT);
}

#[test]
fn a_controller_that_stays_ready_behind_a_failed_identify_is_kept_with_its_rings_and_its_device() {
    assert_eq!(ran("unstopped"), KEPT);
}

#[test]
fn a_controller_that_never_reads_ready_keeps_cc_en_set_and_is_kept_with_its_rings_and_its_device() {
    assert_eq!(
        ran("unready"),
        "connect refused: kept 1, 0 ring frees, 0 while enabled or ready, 0 unmaps, 0 detaches, \
         ASQ written, CC.EN 1, CSTS.RDY 0\n"
    );
}

const FREED: &str = "connect refused: kept 0, 2 ring frees, 0 while enabled or ready, 1 unmaps, 1 \
                     detaches, ASQ written, CC.EN 0, CSTS.RDY 0\n";

#[test]
fn a_controller_that_reads_disabled_behind_a_failed_identify_is_freed_with_its_device() {
    assert_eq!(ran("disabled"), FREED);
}

#[test]
fn a_controller_that_clears_ready_inside_cap_to_and_past_ten_seconds_is_freed_with_its_device() {
    assert_eq!(ran("late"), FREED);
}

#[test]
fn a_failure_ahead_of_the_write_of_the_admin_queue_addresses_frees_as_the_pinned_release_does() {
    assert_eq!(
        ran("ahead"),
        "connect refused: kept 0, 0 ring frees, 0 while enabled or ready, 1 unmaps, 1 detaches, \
         ASQ unwritten, CC.EN 0, CSTS.RDY 1\n"
    );
}

/// The driver finds the controller enabled and ready, with the admin queue addresses of an earlier
/// host. It writes CC.EN = 0, and the controller keeps CSTS.RDY at 1 for 100 more rounds. In those
/// rounds the driver writes no queue address, sets CC.EN at no time and sends no command; once
/// CSTS.RDY reads 0 it writes its own addresses, enables the controller and sends its commands. A
/// driver that enabled the controller at the write of CC.EN = 0 would count an enable, its
/// addresses and its Identify ahead of the 0.
#[test]
fn a_controller_found_enabled_takes_no_address_no_enable_and_no_command_until_csts_rdy_reads_0() {
    assert_eq!(
        ran("found"),
        "controller found enabled: CSTS.RDY read 1 for 100 rounds behind CC.EN = 0; ahead of its 0: \
         0 queue addresses, 0 enables, 0 commands; behind it: ASQ written, CC.EN 1, commands \
         answered\n"
    );
}

/// The driver finds the controller with CC.EN at 0 and CSTS.RDY at 1, with the admin queue addresses
/// of an earlier host: a disable that another connect wrote is still under way. The controller keeps
/// CSTS.RDY at 1 for 100 rounds. In those rounds the driver writes no queue address, sets CC.EN at
/// no time and sends no command; once CSTS.RDY reads 0 it writes its own addresses, enables the
/// controller and sends its commands. A connect that read CC.EN = 0 and enabled the controller at
/// once would count an enable and its addresses ahead of the 0.
#[test]
fn a_controller_found_with_cc_en_0_and_csts_rdy_1_takes_no_address_no_enable_and_no_command_until_csts_rdy_reads_0()
 {
    assert_eq!(
        ran("disabling"),
        "controller found with CC.EN at 0: CSTS.RDY read 1 for 100 rounds behind CC.EN = 0; ahead of \
         its 0: 0 queue addresses, 0 enables, 0 commands; behind it: ASQ written, CC.EN 1, commands \
         answered\n"
    );
}

#[test]
fn a_controller_that_withholds_the_host_identifier_completion_is_kept_with_its_rings_and_its_device()
 {
    assert_eq!(ran("withheld"), KEPT);
}

#[test]
fn a_detach_of_a_ready_controller_takes_the_shutdown_notification_and_frees_the_controller() {
    assert_eq!(
        ran("ready"),
        "detach behind a ready attach: result 0, kept 0, 2 ring frees, 2 while enabled or ready, 1 \
         unmaps, 1 detaches\n"
    );
}

const KEPT_AT_THE_DETACH: &str = "detach behind a failed reset: result -16, kept 1, 0 ring frees, 0 \
                                  while enabled or ready, 0 unmaps, 0 detaches\n";

#[test]
fn a_batched_detach_behind_a_failed_reset_keeps_the_controller_and_returns_ebusy() {
    assert_eq!(ran("refailed"), KEPT_AT_THE_DETACH);
}

#[test]
fn a_detach_behind_a_failed_reset_keeps_the_controller_and_returns_ebusy() {
    assert_eq!(ran("refailed-sync"), KEPT_AT_THE_DETACH);
}

#[test]
fn a_queue_pair_whose_submission_queue_creation_fails_keeps_its_rings_until_the_detach() {
    assert_eq!(
        ran("queue"),
        "queue pair refused: 1 Create I/O CQ commands, 0 frees of its completion ring at the \
         refusal, 1 behind the detach, 0 while enabled or ready, 2 admin ring frees, 0 while \
         enabled or ready\n"
    );
}

const UNFREED: &str = "queue pair refused: 1 Create I/O CQ commands, 0 frees of its completion ring \
                       at the refusal, 0 behind the detach, 0 while enabled or ready, 2 admin ring \
                       frees, 2 while enabled or ready\n";

#[test]
fn a_detach_of_an_enabled_controller_frees_no_ring_of_a_queue_pair_whose_connect_failed() {
    assert_eq!(ran("direct"), UNFREED);
}

#[test]
fn a_reset_sends_no_create_for_a_queue_pair_whose_connect_failed() {
    assert_eq!(ran("reset"), UNFREED);
}

#[test]
fn a_connect_that_fails_ahead_of_its_create_returns_the_queue_id_to_a_retry() {
    assert_eq!(
        ran("early"),
        "queue pair refused ahead of its Create: 0 Create I/O CQ commands at the refusal, the \
         retry connected, 1 in all\n"
    );
}
