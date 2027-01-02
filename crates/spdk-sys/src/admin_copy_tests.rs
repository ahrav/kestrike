//! The caller's buffer of a log page and of a feature never reaches the controller: the library hands
//! the controller a buffer of its own and copies.
//!
//! The test links the C probe [`PROBE`] with the crate's link plan, over the scripted PCI device of
//! `doorbell_tests`. The probe attaches SPDK's NVMe driver and acts as the controller between the
//! driver's polls. It then asks for a log page, sets a feature and reads one, each with a buffer of the
//! C library's heap, and prints for each request the data address the controller was given against the
//! caller's. The link wraps `spdk_vtophys`, whose wrapper returns each virtual address as the bus
//! address, so the address the controller reads in a command is the address the library translated.

use std::process::Command;
use std::string::String;

const PROBE: &str = r#"
#include <rte_memory.h>

#define LOG 512
#define FEATURE 16

static const void *seen;
static int own, done, arrived;
static const uint8_t SENT[FEATURE] = {16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1};

static void answer(const struct spdk_nvme_cmd *cmd)
{
	struct spdk_nvme_cpl *cpl = (struct spdk_nvme_cpl *)(uintptr_t)regs->acq + cq_tail;
	uint8_t *data = (void *)(uintptr_t)cmd->dptr.prp.prp1;
	struct spdk_nvme_ctrlr_data *cdata = (void *)data;
	uint32_t feature = cmd->cdw10 & 0xff;
	uint32_t result = 0;

	switch (cmd->opc) {
	case SPDK_NVME_OPC_ASYNC_EVENT_REQUEST:
		return;
	case SPDK_NVME_OPC_IDENTIFY:
		memset(cdata, 0, PAGE);
		if (feature == SPDK_NVME_IDENTIFY_CTRLR) {
			cdata->ctratt.bits.host_id_exhid_supported = 1;
			cdata->sqes.min = cdata->sqes.max = 6;
			cdata->cqes.min = cdata->cqes.max = 4;
		}
		break;
	case SPDK_NVME_OPC_GET_LOG_PAGE:
		if (own) {
			seen = data;
			memset(data, 0xa5, LOG);
		}
		break;
	case SPDK_NVME_OPC_SET_FEATURES:
		if (feature == SPDK_NVME_FEAT_NUMBER_OF_QUEUES) {
			result = cmd->cdw11;
		}
		if (own && feature == SPDK_NVME_FEAT_HOST_IDENTIFIER) {
			seen = data;
			arrived = memcmp(data, SENT, FEATURE) == 0;
		}
		break;
	case SPDK_NVME_OPC_GET_FEATURES:
		if (own && feature == SPDK_NVME_FEAT_HOST_IDENTIFIER) {
			seen = data;
			memset(data, 0x5a, FEATURE);
		}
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

static void attach(void *ctx, const struct spdk_nvme_transport_id *trid,
		   struct spdk_nvme_ctrlr *ctrlr, const struct spdk_nvme_ctrlr_opts *opts)
{
	(void)ctx;
	(void)trid;
	(void)opts;
	attached = ctrlr;
}

static void ended(void *context, const struct spdk_nvme_cpl *cpl)
{
	(void)context;
	done = spdk_nvme_cpl_is_error(cpl) ? -1 : 1;
}

/* Runs the controller and the driver's poll until the request submitted with status `rc` has ended. */
static void finish(int rc, const char *what)
{
	int round;

	if (rc != 0) {
		stop(what);
	}
	for (round = 0; round < ROUNDS && done == 0; round++) {
		step();
		spdk_nvme_ctrlr_process_admin_completions(attached);
	}
	if (done != 1 || seen == NULL) {
		stop(what);
	}
}

static int filled(const uint8_t *bytes, size_t len, uint8_t with)
{
	size_t at;

	for (at = 0; at < len; at++) {
		if (bytes[at] != with) {
			return 0;
		}
	}
	return 1;
}

static void report(const char *road, const void *caller, int bytes)
{
	printf("%s: the controller is given the caller's address: %d; its address lies in the "
	       "library's memory: %d; the caller's buffer lies there: %d; the bytes arrived: %d\n",
	       road, seen == caller, rte_mem_virt2memseg(seen, NULL) != NULL,
	       rte_mem_virt2memseg(caller, NULL) != NULL, bytes);
	seen = NULL;
	done = 0;
}

int main(int argc, char **argv)
{
	struct spdk_env_opts env = {.opts_size = sizeof(env)};
	struct spdk_nvme_transport_id trid = {};
	struct spdk_nvme_ctrlr_opts opts;
	struct spdk_nvme_probe_ctx *probe;
	struct spdk_nvme_detach_ctx *detach = NULL;
	struct spdk_nvme_cmd raw = {.opc = SPDK_NVME_OPC_GET_LOG_PAGE};
	union spdk_nvme_cap_register cap = {.raw = 0};
	union spdk_nvme_vs_register vs = {.raw = 0};
	uint8_t *page = malloc(LOG), *sent = malloc(FEATURE), *got = malloc(FEATURE);
	int handed = argc == 2 && strcmp(argv[1], "handed") == 0;
	int rc = -EAGAIN, round;

	if (argc > 2 || (argc == 2 && !handed) || page == NULL || sent == NULL || got == NULL) {
		stop("its argument or its buffers");
	}
	spdk_env_opts_init(&env);
	env.name = "spdk-sys-admin-copy";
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
	own = 1;
	memset(page, 0, LOG);
	if (handed) {
		/* The raw admin road takes the caller's buffer as the request's own. */
		raw.nsid = SPDK_NVME_GLOBAL_NS_TAG;
		raw.cdw10 = SPDK_NVME_LOG_HEALTH_INFORMATION | ((LOG / 4 - 1) << 16);
		rc = spdk_nvme_ctrlr_cmd_admin_raw(attached, &raw, page, LOG, ended, NULL);
	} else {
		rc = spdk_nvme_ctrlr_cmd_get_log_page(attached, SPDK_NVME_LOG_HEALTH_INFORMATION,
						      SPDK_NVME_GLOBAL_NS_TAG, page, LOG, 0, ended,
						      NULL);
	}
	finish(rc, "the log page");
	report("log page", page, filled(page, LOG, 0xa5));
	if (!handed) {
		memcpy(sent, SENT, FEATURE);
		rc = spdk_nvme_ctrlr_cmd_set_feature(attached, SPDK_NVME_FEAT_HOST_IDENTIFIER, 1, 0,
						     sent, FEATURE, ended, NULL);
		finish(rc, "the set feature");
		report("set feature", sent, arrived);
		memset(got, 0, FEATURE);
		rc = spdk_nvme_ctrlr_cmd_get_feature(attached, SPDK_NVME_FEAT_HOST_IDENTIFIER, 1, got,
						     FEATURE, ended, NULL);
		finish(rc, "the get feature");
		report("get feature", got, filled(got, FEATURE, 0x5a));
	}
	own = 0;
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

fn ran(road: Option<&str>) -> String {
    let dir = crate::generators_tests::scratch("admin-copy");
    let stem = "admin_copy_probe";
    let files = ["c", "o"].map(|kind| dir.join(stem).with_extension(kind));
    let files = files
        .into_iter()
        .chain([dir.join(stem), dir.join("stub.rs")]);
    let flags = crate::generated_tests::install_answers().cflags;
    let source = std::format!("{}{PROBE}", crate::doorbell_tests::device());
    let wrapped = crate::doorbell_tests::WRAPPED;
    let binary = crate::registry_tests::compiled_probe(&dir, stem, &source, &flags, &wrapped);
    let mut command = Command::new(&binary);
    command.args(road);
    let (status, stdout, stderr) = crate::doorbell_tests::contained(&dir, &mut command);
    for file in files {
        std::fs::remove_file(file).unwrap();
    }
    std::fs::remove_dir(&dir).unwrap();
    assert!(
        status.is_some_and(|status| status.success()),
        "the probe with the argument {road:?} ended {status:?} within {:?}:\n{stdout}\n{stderr}",
        crate::sigbus_tests::BOUND
    );
    stdout
}

fn line(road: &str, handed: u8, library: u8) -> String {
    std::format!(
        "{road}: the controller is given the caller's address: {handed}; its address lies in the \
         library's memory: {library}; the caller's buffer lies there: 0; the bytes arrived: 1\n"
    )
}

/// For a log page, a feature set and a feature read, the three admin requests a caller gives a buffer
/// of its own, the controller is given an address other than the caller's, which lies in the memory
/// the library allocates from, where the caller's buffer does not lie. The 16 bytes of the feature set
/// reach the controller at that address, and the bytes the controller writes there, 512 of a log page
/// and 16 of a feature, reach the caller's buffer at the completion.
///
/// The control runs the same log page down the raw admin road, which takes the caller's buffer as the
/// request's own: the controller is then given the caller's address, outside the library's memory. A
/// probe that could not tell a handed address from a copied one would print the same line for both.
#[test]
fn the_controller_is_given_the_library_s_buffer_for_a_log_page_and_a_feature_and_never_the_caller_s()
 {
    let copied = [
        line("log page", 0, 1),
        line("set feature", 0, 1),
        line("get feature", 0, 1),
    ];
    assert_eq!(ran(None), copied.concat());
    assert_eq!(ran(Some("handed")), line("log page", 1, 0), "the control");
}
