//! One hosted client's dataplane as a unit of the service manager, and the
//! steps a host exercise runs against it. The first word names the step and
//! `--state <dir>` addresses the client:
//!
//! ```text
//! kestrike-client serve --state <dir> --mappings <state dir>/mappings \
//!     --peer <owner IPv4>:<port> <size words>
//! kestrike-client stop --state <dir> -- systemctl stop <unit>
//! kestrike-client check --state <dir>
//! kestrike-client start-fail --state <dir> --mappings <state dir>/mappings \
//!     --peer <IPv4 with no recorded next hop>:<port> <size words>
//! ```
//!
//! The size words, each required, give every field of the dataplane's
//! configuration:
//!
//! ```text
//! --pool <kind>:<count>x<bytes>   once for each pool of the arena: packet-receive,
//!                                 packet-header, read-response, receive-write,
//!                                 maintenance, reservation
//! --page 2M|1G                    the arena's hugepage size
//! --node <n>                      the NUMA node the arena binds to
//! --reserve <buffers>             receive buffers kept from data use
//! --descriptors <count>           descriptors of the payload pool
//! --batch <datagrams>             datagrams one transport call carries at most
//! --port <UDP port>               this host's base UDP port
//! --hugepage-dir <dir>            the hugepage mount of the environment
//! --recovery-ms <n>               the deadline of an in-place recovery of the port
//! --teardown-ms <n>               the deadline of the release's watched steps
//! --no-iommu allowed|refused      whether this host may run without an IOMMU
//! ```
//!
//! `serve` reads the free hugepages of each page size, brings the dataplane
//! up from the mappings `kestrike-bind` wrote for the client's ENI, reads
//! them again, publishes the state directory's `ready` record, prints its
//! `READY` line and, where the variable `NOTIFY_SOCKET` names the service
//! manager's socket, sends `READY=1` there. It then waits for SIGTERM,
//! releases the dataplane in order, reads the free hugepages a third time,
//! publishes the `end` record and prints its `END` line. It exits 0 only
//! where it reported ready, the release ran to its end, the third count
//! equals the first and the second is lower.
//!
//! `stop` runs the words behind `--` as the service manager's stop of the
//! unit and exits 0 only where they ended at 0 and the `end` record reads a
//! `serve` that ended as above.
//!
//! `start-fail` is a start whose peer has no recorded next hop. It exits 0
//! only where the start failed at the stations stage, behind the started
//! port, the release ran to its end, the count read where the release began
//! is lower than the first and the third equals the first.
//!
//! `check` reads the host's free hugepages and the `end` record and prints
//! one line, `RESULT {"ok": <bool>, "open": null, "reason_code": <text or
//! null>, "format_version": null, "first_hit_ms": null, "refill_s": null}`,
//! where `ok` is true only where it read both, the host's count equals the
//! recorded first count and the record reads a release that ran to its end.
//! It exits 0 once the line is printed.
//!
//! Every step exits 2 for words it refuses, with the usage line, before any
//! effect, and 1 where it ended otherwise than its rule for 0 asks. Behind
//! a stop the device does not prove, the supervisor parks the process with
//! its memory held.
//!
//! The process runs as root on a host with the hugepages its words size
//! reserved, and as a unit with unlimited locked memory and a stop timeout
//! above `--teardown-ms`.

use std::process::ExitCode;

fn main() -> ExitCode {
    let notify = std::env::var_os("NOTIFY_SOCKET");
    ExitCode::from(kestrike::native::run_client(
        std::env::args_os().skip(1),
        notify,
    ))
}
