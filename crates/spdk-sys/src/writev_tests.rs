use std::string::String;
use std::vec::Vec;

const NAMESPACE: [(&str, &str); 3] = [
    (
        "	case SPDK_NVME_OPC_ASYNC_EVENT_REQUEST:\n",
        "		event = cmd->cid;\n",
    ),
    (
        "\t\t\tcdata->cqes.min = cdata->cqes.max = 4;\n",
        "\t\t\tcdata->nn = 2;\n\t\t\tcdata->mdts = 6;\n",
    ),
    (
        "\t\tmemset(cdata, 0, PAGE);\n",
        r#"		if ((cmd->cdw10 & 0xff) == SPDK_NVME_IDENTIFY_ACTIVE_NS_LIST) {
			*(uint32_t *)(void *)cdata = removed ? 0 : 1;
		}
		if ((cmd->cdw10 & 0xff) == SPDK_NVME_IDENTIFY_NS) {
			struct spdk_nvme_ns_data *nsdata = (void *)cdata;

			nsdata->nsze = nsdata->ncap = nsdata->nuse = 1ULL << 45;
			nsdata->lbaf[0].lbads = 9;
		}
"#,
    ),
];

const LISTS: &str = r#"
typedef int (*form)(struct spdk_nvme_ns *, struct spdk_nvme_qpair *, uint64_t, uint32_t, spdk_nvme_cmd_cb,
		    void *, spdk_nvme_req_reset_sgl_cb, spdk_nvme_req_next_sge_cb);

int spdk_sys_nvme_ns_writev_whole(struct spdk_nvme_ns *ns, struct spdk_nvme_qpair *qpair, uint64_t lba,
				  uint32_t lba_count, spdk_nvme_cmd_cb cb_fn, void *cb_arg,
				  spdk_nvme_req_reset_sgl_cb reset_sgl_fn,
				  spdk_nvme_req_next_sge_cb next_sge_fn);

static int library(struct spdk_nvme_ns *ns, struct spdk_nvme_qpair *qpair, uint64_t lba, uint32_t count,
		   spdk_nvme_cmd_cb cb, void *arg, spdk_nvme_req_reset_sgl_cb reset,
		   spdk_nvme_req_next_sge_cb next)
{
	return spdk_nvme_ns_cmd_writev(ns, qpair, lba, count, cb, arg, 0, reset, next);
}

static const form FORMS[2] = {library, spdk_sys_nvme_ns_writev_whole};

static struct {
	uint32_t count, piece, within;
	struct {
		uint8_t *at;
		uint32_t len;
	} pieces[18];
} list;
static uint8_t *memory;
static uint32_t io_sq_head, io_phase = 1;
static void reset_list(void *context, uint32_t offset)
{
	(void)context;
	list.piece = 0;
	while (list.piece < list.count && offset >= list.pieces[list.piece].len) {
		offset -= list.pieces[list.piece++].len;
	}
	list.within = offset;
}

static int next_piece(void *context, void **address, uint32_t *length)
{
	(void)context;
	if (list.piece >= list.count) {
		return -1;
	}
	*address = list.pieces[list.piece].at + list.within;
	*length = list.pieces[list.piece++].len - list.within;
	list.within = 0;
	return 0;
}

static uint32_t laid(uint32_t count, uint32_t first, uint32_t last)
{
	uint32_t total = 0, n;

	list.count = count;
	for (n = 0; n < count; n++) {
		uint32_t len = n == 0 ? first : n + 1 == count ? last : PAGE;

		list.pieces[n].at = memory + 2 * n * PAGE + (n == 0 ? PAGE - first : 0);
		list.pieces[n].len = len;
		total += len;
	}
	return total / 512;
}

static void finish(struct spdk_nvme_qpair *qpair)
{
	struct spdk_nvme_cpl made = {.sqid = spdk_nvme_qpair_get_id(qpair)};

	made.cid = iosq[io_sq_head].cid;
	io_sq_head = (io_sq_head + 1) % 256;
	made.sqhd = io_sq_head;
	made.status.p = io_phase;
	iocq[io_cq_tail] = made;
	io_cq_tail = (io_cq_tail + 1) % 256;
	io_phase ^= io_cq_tail == 0;
	__real_spdk_nvme_qpair_process_completions(qpair, 0);
}

static void sent(struct spdk_nvme_ns *ns, struct spdk_nvme_qpair *qpair, uint32_t count, uint32_t first,
		 uint32_t last)
{
	uint32_t sectors = laid(count, first, last), entries = count - 1, which;
	struct spdk_nvme_cmd cmds[2];
	uint64_t pages[2][18] = {};

	for (which = 0; which < 2; which++) {
		if (FORMS[which](ns, qpair, 0x123456789abULL, sectors, done, NULL, reset_list, next_piece) != 0) {
			stop("a list's submit");
		}
		cmds[which] = iosq[io_sq_head];
		if (entries > 1) {
			memcpy(pages[which], (void *)(uintptr_t)cmds[which].dptr.prp.prp2,
			       entries * sizeof(uint64_t));
			cmds[which].dptr.prp.prp2 = 0;
		}
		cmds[which].cid = 0;
		finish(qpair);
	}
	printf("%u pieces: opcode %u, namespace %u, lba 0x%x%08x, %u sectors, %s command, %s page list\n",
	       count, cmds[1].opc, cmds[1].nsid, cmds[1].cdw11, cmds[1].cdw10, (cmds[1].cdw12 & 0xffff) + 1,
	       memcmp(&cmds[0], &cmds[1], sizeof(cmds[0])) == 0 ? "the same" : "another",
	       memcmp(pages[0], pages[1], sizeof(pages[0])) == 0 ? "the same" : "another");
}

static void refused(const char *what, struct spdk_nvme_ns *ns, struct spdk_nvme_qpair *qpair, uint32_t sectors,
		    uint32_t most)
{
	uint32_t which, taken[2], out;
	int rc[2], ended[2];

	for (which = 0; which < 2; which++) {
		calls = failed = rc[which] = 0;
		for (taken[which] = 0; taken[which] < most; taken[which]++) {
			rc[which] = FORMS[which](ns, qpair, 8, sectors, done, NULL, reset_list, next_piece);
			if (rc[which] != 0) {
				break;
			}
		}
		__real_spdk_nvme_qpair_process_completions(qpair, 0);
		ended[which] = failed;
		for (out = taken[which] - calls; out > 0; out--) {
			finish(qpair);
		}
	}
	printf("%s: %d behind %u taken, %d of them failed, and %d behind %u, %d\n", what, rc[0], taken[0],
	       ended[0], rc[1], taken[1], ended[1]);
}

static void noticed(int gone)
{
	struct spdk_nvme_cpl *posted = (struct spdk_nvme_cpl *)(uintptr_t)regs->acq + cq_tail;

	removed = gone;
	memset(posted, 0, sizeof(*posted));
	posted->cdw0 = SPDK_NVME_ASYNC_EVENT_TYPE_NOTICE | SPDK_NVME_ASYNC_EVENT_NS_ATTR_CHANGED << 8;
	posted->sqhd = sq_head;
	posted->cid = event;
	posted->status.p = phase;
	cq_tail = (cq_tail + 1) % (regs->aqa.bits.acqs + 1);
	if (cq_tail == 0) {
		phase ^= 1;
	}
	spdk_nvme_ctrlr_process_admin_completions(attached);
	if (spdk_nvme_ctrlr_is_active_ns(attached, 1) == gone) {
		stop("the notice of a changed namespace");
	}
}

int main(void)
{
	struct spdk_env_opts env = {.opts_size = sizeof(env)};
	struct spdk_nvme_transport_id trid = {};
	struct spdk_nvme_ctrlr_opts opts;
	struct spdk_nvme_io_qpair_opts queue;
	struct spdk_nvme_probe_ctx *probe;
	struct spdk_nvme_qpair *qpair;
	struct spdk_nvme_ns *ns;
	union spdk_nvme_cap_register cap = {.raw = 0};
	union spdk_nvme_vs_register vs = {.raw = 0};
	int rc = -EAGAIN, round;
	uint32_t sectors;
"#;

const RUN: &str = r#"
	ns = spdk_nvme_ctrlr_get_ns(attached, 1);
	memory = spdk_zmalloc(40 * PAGE, PAGE, NULL, SPDK_ENV_NUMA_ID_ANY, SPDK_MALLOC_DMA);
	if (ns == NULL || memory == NULL || spdk_nvme_ns_get_sector_size(ns) != 512) {
		stop("the namespace or the memory");
	}
	sent(ns, qpair, 1, PAGE, PAGE);
	sent(ns, qpair, 2, PAGE, PAGE);
	sent(ns, qpair, 18, 512, 1024);
	sectors = laid(3, PAGE, PAGE);
	refused("no request left", ns, qpair, sectors, 1000);
	refused("a list that ends early", ns, qpair, sectors + 8, 1);
	noticed(1);
	refused("a removed namespace", ns, qpair, sectors, 1);
	noticed(0);
	spdk_nvme_ctrlr_fail(attached);
	refused("a failed controller", ns, qpair, sectors, 1);
	fflush(stdout);
	_exit(0);
}
"#;

#[test]
fn a_list_write_in_one_command_is_the_library_s_own_vectored_write_and_is_refused_as_it_is() {
    let mut controller = String::from(crate::reap_tests::controller());
    for (line, more) in NAMESPACE {
        assert_eq!(controller.matches(line).count(), 1, "{line}");
        controller = controller.replace(line, &std::format!("{line}{more}"));
    }
    let source = std::format!(
        "{}static uint16_t event;\nstatic int removed;\n{controller}{LISTS}{}{RUN}",
        crate::doorbell_tests::device(),
        crate::reap_tests::attached()
    );
    let printed = crate::reap_tests::printed("writev_probe", &source);
    let lines: Vec<&str> = printed.lines().collect();
    assert_eq!(
        lines,
        [
            "1 pieces: opcode 1, namespace 1, lba 0x123456789ab, 8 sectors, the same command, the same page list",
            "2 pieces: opcode 1, namespace 1, lba 0x123456789ab, 16 sectors, the same command, the same page list",
            "18 pieces: opcode 1, namespace 1, lba 0x123456789ab, 131 sectors, the same command, the same page list",
            "no request left: -12 behind 512 taken, 0 of them failed, and -12 behind 512, 0",
            "a list that ends early: 0 behind 1 taken, 1 of them failed, and 0 behind 1, 1",
            "a removed namespace: -22 behind 0 taken, 0 of them failed, and -22 behind 0, 0",
            "a failed controller: -6 behind 0 taken, 0 of them failed, and -6 behind 0, 0",
        ]
    );
}
