//! For each value of bit 8 of `OACS`, the attach of an NVMe PCIe controller sends zero Doorbell
//! Buffer Config commands, and the same number of DPDK heap allocations remain outstanding after
//! each attach.
//!
//! The test links the C probe [`PROBE`] with the crate's link plan. The probe attaches SPDK's
//! NVMe driver to a hooked PCI device whose BAR is the probe's memory. Between the driver's
//! polls it acts as the controller: it sets `CSTS` from `CC` and completes each admin command.
//! The probe prints the value the library read for `OACS` bit 8, the number of Doorbell Buffer
//! Config commands received, and the number of DPDK heap allocations outstanding after the
//! attach.

use std::path::Path;
use std::process::{Command, ExitStatus};
use std::string::String;

pub(crate) const WRAPPED: [&str; 3] = [
    "spdk_vtophys",
    "spdk_pci_device_claim",
    "spdk_pci_device_unclaim",
];

/// `device` returns C source from [`PROBE`] for the scripted PCI device and the wrappers for the
/// symbols in [`WRAPPED`].
pub(crate) fn device() -> String {
    let (device, script) = PROBE.split_once("static void answer(").unwrap();
    let (_, wrappers) = script.split_once("uint64_t __wrap_spdk_vtophys(").unwrap();
    let (wrappers, _) = wrappers.split_once("static long allocations(").unwrap();
    std::format!("{device}uint64_t __wrap_spdk_vtophys({wrappers}")
}

/// For both `offered` and `requested`, the scripted controller sets `OACS` bit 8 in its Identify
/// data to advertise Doorbell Buffer Config.
///
/// The probe runs without hugepages, so the link wraps `spdk_vtophys` and the wrapper returns
/// each virtual address as the bus address.
const PROBE: &str = r#"#define _GNU_SOURCE
#include <errno.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <rte_lcore.h>
#include <rte_malloc.h>

#include <spdk/env.h>
#include <spdk/nvme.h>
#include <spdk/nvme_spec.h>
#include <spdk/pci_ids.h>

#define PAGE 4096

#define ROUNDS 1000000

static union {
	struct spdk_nvme_registers registers;
	uint8_t bytes[2 * PAGE];
} bar __attribute__((aligned(PAGE)));
static volatile struct spdk_nvme_registers *regs = &bar.registers;
static uint8_t config[256];
static struct spdk_nvme_ctrlr *attached;
static uint32_t sq_head, cq_tail, phase;
static const uint8_t HOST[16] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16};
static int answered, identified, offered, requests;

static int map_bar(struct spdk_pci_device *dev, uint32_t index, void **mapped, uint64_t *physical,
		   uint64_t *size)
{
	(void)dev;
	if (index != 0) {
		return -ENODEV;
	}
	*mapped = &bar.registers;
	*physical = 0;
	*size = sizeof(bar);
	return 0;
}

static int unmap_bar(struct spdk_pci_device *dev, uint32_t index, void *address)
{
	(void)dev;
	(void)index;
	(void)address;
	return 0;
}

static int cfg_read(struct spdk_pci_device *dev, void *value, uint32_t len, uint32_t offset)
{
	(void)dev;
	if (offset > sizeof(config) || len > sizeof(config) - offset) {
		return -EINVAL;
	}
	memcpy(value, config + offset, len);
	return 0;
}

static int cfg_write(struct spdk_pci_device *dev, void *value, uint32_t len, uint32_t offset)
{
	(void)dev;
	if (offset > sizeof(config) || len > sizeof(config) - offset) {
		return -EINVAL;
	}
	memcpy(config + offset, value, len);
	return 0;
}

static struct spdk_pci_device device = {
	.id = {.class_id = SPDK_PCI_CLASS_NVME},
	.numa_id = SPDK_ENV_NUMA_ID_ANY,
	.type = "scripted",
	.map_bar = map_bar,
	.unmap_bar = unmap_bar,
	.cfg_read = cfg_read,
	.cfg_write = cfg_write,
	.internal = {.claim_fd = -1},
};

static void stop(const char *what)
{
	fprintf(stderr, "the probe stopped: %s\n", what);
	_exit(99);
}

static int attach_refused(const struct spdk_pci_addr *address)
{
	(void)address;
	return -ENODEV;
}

static void detached(struct spdk_pci_device *dev)
{
	(void)dev;
}

static struct spdk_pci_device_provider provider = {
	.name = "scripted",
	.attach_cb = attach_refused,
	.detach_cb = detached,
};

static void answer(const struct spdk_nvme_cmd *cmd)
{
	struct spdk_nvme_cpl *cpl = (struct spdk_nvme_cpl *)(uintptr_t)regs->acq + cq_tail;
	struct spdk_nvme_ctrlr_data *cdata = (void *)(uintptr_t)cmd->dptr.prp.prp1;
	uint32_t result = 0;

	switch (cmd->opc) {
	case SPDK_NVME_OPC_ASYNC_EVENT_REQUEST:
		return;
	case SPDK_NVME_OPC_IDENTIFY:
		if (cmd->dptr.prp.prp1 % PAGE != 0) {
			stop("an Identify buffer that starts inside a page");
		}
		memset(cdata, 0, PAGE);
		if ((cmd->cdw10 & 0xff) == SPDK_NVME_IDENTIFY_CTRLR) {
			cdata->oacs.doorbell_buffer_config = offered;
			cdata->ctratt.bits.host_id_exhid_supported = 1;
			cdata->sqes.min = cdata->sqes.max = 6;
			cdata->cqes.min = cdata->cqes.max = 4;
		}
		break;
	case SPDK_NVME_OPC_SET_FEATURES:
		if ((cmd->cdw10 & 0xff) == SPDK_NVME_FEAT_HOST_IDENTIFIER) {
			if ((cmd->cdw11 & 1) == 0 || memcmp(cdata, HOST, sizeof(HOST)) != 0) {
				stop("a Host Identifier other than its own");
			}
			identified = 1;
		}
		if ((cmd->cdw10 & 0xff) == SPDK_NVME_FEAT_NUMBER_OF_QUEUES) {
			result = cmd->cdw11;
		}
		break;
	case SPDK_NVME_OPC_DOORBELL_BUFFER_CONFIG:
		requests++;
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

uint64_t __wrap_spdk_vtophys(const void *buffer, uint64_t *size)
{
	(void)size;
	return (uintptr_t)buffer;
}

int __wrap_spdk_pci_device_claim(struct spdk_pci_device *dev)
{
	return dev == &device ? 0 : -ENODEV;
}

void __wrap_spdk_pci_device_unclaim(struct spdk_pci_device *dev)
{
	if (dev != &device) {
		stop("an unclaim of another device");
	}
}

static long allocations(void)
{
	struct rte_malloc_socket_stats stats;
	long count = 0;
	unsigned int index;

	for (index = 0; index < rte_socket_count(); index++) {
		if (rte_malloc_get_socket_stats(rte_socket_id_by_idx(index), &stats) != 0) {
			stop("the heap's statistics");
		}
		count += stats.alloc_count;
	}
	return count;
}

static void attach(void *ctx, const struct spdk_nvme_transport_id *trid,
		   struct spdk_nvme_ctrlr *ctrlr, const struct spdk_nvme_ctrlr_opts *opts)
{
	(void)ctx;
	(void)trid;
	(void)opts;
	attached = ctrlr;
}

static void request_answered(void *context, const struct spdk_nvme_cpl *cpl)
{
	(void)context;
	answered = spdk_nvme_cpl_is_error(cpl) ? -1 : 1;
}

static void request(void)
{
	struct spdk_nvme_cmd cmd = {.opc = SPDK_NVME_OPC_DOORBELL_BUFFER_CONFIG};
	void *pages[2];
	int index, round;

	for (index = 0; index < 2; index++) {
		pages[index] = spdk_zmalloc(PAGE, PAGE, NULL, SPDK_ENV_NUMA_ID_ANY, SPDK_MALLOC_DMA);
		if (pages[index] == NULL) {
			stop("a page of its own request");
		}
	}
	cmd.dptr.prp.prp1 = (uintptr_t)pages[0];
	cmd.dptr.prp.prp2 = (uintptr_t)pages[1];
	if (spdk_nvme_ctrlr_cmd_admin_raw(attached, &cmd, NULL, 0, request_answered, NULL) != 0) {
		stop("the submission of its own request");
	}
	for (round = 0; round < ROUNDS && answered == 0; round++) {
		step();
		spdk_nvme_ctrlr_process_admin_completions(attached);
	}
	if (answered != 1) {
		stop("the answer to its own request");
	}
}

int main(int argc, char **argv)
{
	struct spdk_env_opts env = {.opts_size = sizeof(env)};
	struct spdk_nvme_transport_id trid = {};
	struct spdk_nvme_ctrlr_opts opts;
	struct spdk_nvme_probe_ctx *probe;
	struct spdk_nvme_detach_ctx *detach = NULL;
	union spdk_nvme_cap_register cap = {.raw = 0};
	union spdk_nvme_vs_register vs = {.raw = 0};
	const char *mode = argc == 2 ? argv[1] : "";
	int requested = strcmp(mode, "requested") == 0;
	long before, held;
	char claim[64];
	int bit, rc = -EAGAIN, round;

	offered = requested || strcmp(mode, "offered") == 0;
	if (argc > 2 || (argc == 2 && !offered)) {
		stop("its argument");
	}
	spdk_env_opts_init(&env);
	env.name = "spdk-sys-doorbell";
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
	before = allocations();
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
	if (rc != 0 || attached == NULL || !identified) {
		stop("the attach");
	}
	snprintf(claim, sizeof(claim), "/var/tmp/spdk_pci_lock_%04x:%02x:%02x.%x", device.addr.domain,
		 device.addr.bus, device.addr.dev, device.addr.func);
	if (device.internal.claim_fd != -1 || access(claim, F_OK) == 0) {
		stop("a claim of its device under /var/tmp");
	}
	if (requested) {
		request();
	}
	bit = spdk_nvme_ctrlr_get_data(attached)->oacs.doorbell_buffer_config;
	held = allocations() - before;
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
	printf("OACS bit 8 read %d: %d Doorbell Buffer Config commands, %ld allocations\n", bit,
	       requests, held);
	return 0;
}
"#;

pub(crate) fn contained(dir: &Path, command: &mut Command) -> (Option<ExitStatus>, String, String) {
    let runtime = dir.join("runtime");
    std::fs::create_dir(&runtime).unwrap();
    command.env("RUNTIME_DIRECTORY", &runtime);
    let ended = crate::sigbus_tests::waited(command);
    let dpdk = runtime.join("dpdk");
    if let Ok(prefixes) = std::fs::read_dir(&dpdk) {
        for prefix in prefixes {
            std::fs::remove_dir(prefix.unwrap().path()).unwrap();
        }
        std::fs::remove_dir(&dpdk).unwrap();
    }
    std::fs::remove_dir(&runtime).unwrap();
    ended
}

fn ran(binary: &Path, mode: Option<&str>) -> String {
    let mut command = Command::new(binary);
    command.args(mode);
    let (status, stdout, stderr) = contained(binary.parent().unwrap(), &mut command);
    assert!(
        status.is_some_and(|status| status.success()),
        "the probe with the argument {mode:?} ended {status:?} within {:?}:\n{stdout}\n{stderr}",
        crate::sigbus_tests::BOUND
    );
    stdout
}

#[test]
fn an_attach_requests_the_same_of_a_controller_for_each_value_of_oacs_bit_8() {
    let dir = crate::generators_tests::scratch("doorbell");
    let files = [
        "doorbell_probe.c",
        "doorbell_probe.o",
        "doorbell_probe",
        "stub.rs",
    ]
    .map(|name| dir.join(name));
    let flags = crate::generated_tests::install_answers().cflags;
    let binary =
        crate::registry_tests::compiled_probe(&dir, "doorbell_probe", PROBE, &flags, &WRAPPED);
    let [plain, offered, requested] =
        [None, Some("offered"), Some("requested")].map(|mode| ran(&binary, mode));
    for file in &files {
        std::fs::remove_file(file).unwrap();
    }
    std::fs::remove_dir(&dir).unwrap();
    let line = |commands: u8, allocations: u64| {
        std::format!(
            "OACS bit 8 read 1: {commands} Doorbell Buffer Config commands, {allocations} \
             allocations\n"
        )
    };
    let allocations = plain
        .strip_prefix("OACS bit 8 read 0: 0 Doorbell Buffer Config commands, ")
        .and_then(|rest| rest.strip_suffix(" allocations\n"))
        .and_then(|count| count.parse::<u64>().ok())
        .unwrap_or_else(|| std::panic!("the attach with bit 8 clear printed:\n{plain}"));
    assert_eq!(
        offered,
        line(0, allocations),
        "the attach to a controller that offers Doorbell Buffer Config"
    );
    assert_eq!(
        requested,
        line(1, allocations.checked_add(2).unwrap()),
        "the probe's own request of two pages"
    );
}
