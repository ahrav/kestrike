# Shared EBS release comparison driver

Build and review the pins before reserving the host. A and B must be clean
detached checkouts. Use the repository's pinned toolchain and native build.
Run the builds without `CARGO_PROFILE_*`, `RUSTFLAGS`, or
`CARGO_ENCODED_RUSTFLAGS` overrides. The build script takes the selected tree's
workspace profile and lock, adds the single driver package to the workspace
and lock in a separate build directory, and builds from links to the pinned
source. The original trees stay untouched. Example from this directory:

```bash
export A_CHECKOUT=/absolute/path/to/A B_CHECKOUT=/absolute/path/to/B
export BUILD_ROOT=/absolute/path/to/new/builds BIN_DIR=/absolute/path/to/new/bin
mkdir -m 700 -- "$BUILD_ROOT" "$BIN_DIR"
git clone --no-checkout https://github.com/ahrav/kestrike.git "$A_CHECKOUT"
git clone --no-checkout https://github.com/ahrav/kestrike.git "$B_CHECKOUT"
git -C "$A_CHECKOUT" fetch origin refs/heads/ksw/ksw-sd1/741-u1-account-scan
git -C "$B_CHECKOUT" fetch origin 97c8191ea06bc71013813b380ebfa419a8cddcd9
git -C "$A_CHECKOUT" switch --detach a07ba799a8f085ce6c058aabf34011be665cbdad
git -C "$B_CHECKOUT" switch --detach 97c8191ea06bc71013813b380ebfa419a8cddcd9
test "$(git -C "$A_CHECKOUT" rev-parse HEAD^2)" = "$(git -C "$B_CHECKOUT" rev-parse HEAD)"
bash build.sh A "$A_CHECKOUT" "$BUILD_ROOT/A" "$BIN_DIR"
bash build.sh B1 "$B_CHECKOUT" "$BUILD_ROOT/B1" "$BIN_DIR"
bash build.sh B2 "$B_CHECKOUT" "$BUILD_ROOT/B2" "$BIN_DIR"
(cd "$B_CHECKOUT" && cargo build --locked --release --bin kestrike-bind)
install -m 0555 -- "$B_CHECKOUT/target/release/kestrike-bind" "$BIN_DIR/kestrike-bind"
stat -c '%s %n' -- "$BIN_DIR/A" "$BIN_DIR/B1" "$BIN_DIR/B2" "$BIN_DIR/kestrike-bind"
```

Keep the three `build-inputs.sha256` files and record the four executable
SHA-256 digests. Use B1 and B2 as built; record whether their bytes differ.

## Admit the host and bind

The comparison erases the first 32 KiB of the named namespace once per run.
Use a dedicated, disposable io2 EBS volume (at least 4 GiB), attached with
DeleteOnTermination false. Reserve the host exclusively. Confirm the volume's
type and deletion setting with the operator who prepared the attachment.
Leave both the boot volume and any cell measurement volume out of this run.
Follow `docs/runbooks/failover/RB-bind-volume.md` in B. Use its required host
root access, manifest, IOMMU posture and idle-namespace preconditions. Provide
the absolute path of every other owner's state directory as an additional
argument to `bind.sh`. Use `NO_IOMMU=1` only on a host on the no-IOMMU allowlist.
Reserve the 2 MiB huge pages and memlock allowance for the arena and native
runtime before binding. CORE must be a single allowed processor on NUMA node 0.

```bash
export BDF=0000:00:00.0 VOLUME=vol-00000000000000000 CONTROLLER=nvmeN EBS_TYPE=io2
export STATE=/absolute/persistent/private/state EVIDENCE=/absolute/path/to/new/evidence
export WC_MANIFEST=/absolute/path/to/approved/manifest CORE=12 NO_IOMMU=0
install -d -m 0700 -- "$STATE"
bash bind.sh dedicated-disposable-ebs
(cd "$BIN_DIR" && sha256sum -- A B1 B2) > "$EVIDENCE/drivers.sha256"
python3 -B issuer.py delete-on-termination=false | tee "$EVIDENCE/issuer.log"
```

Substitute the actual controller, volume, paths and core above. Use `set -euo
pipefail` in the operator shell. `bind.sh` verifies the NVMe serial and BDF,
checks the backing PCI devices for `/` and `/boot` (including EFI if present),
runs the binder's holders check, and records the resulting mappings digest.
The issuer verifies the same binding and IMDS identity. It generates the host
key and signs an attachment label from the recorded boot, BDF and namespace.
It keeps the key in the private state directory. Leave that directory intact
if issuance is interrupted, and reconcile it before any further operation.

## Smoke and compare

Export the host's qualified serving bounds (decimal microseconds for the time
values). Use the same values for smoke and the comparison.

```bash
read -r -p 'N_REG N_RETRY T_REPORT T_PA WINDOW REPORT_PERIOD CLOCK_ERROR: ' \
  KESTRIKE_N_REG KESTRIKE_N_RETRY KESTRIKE_T_REPORT KESTRIKE_T_PA \
  KESTRIKE_SERVING_WINDOW_US KESTRIKE_REPORT_PERIOD_US KESTRIKE_CLOCK_ERROR_US
export KESTRIKE_N_REG KESTRIKE_N_RETRY KESTRIKE_T_REPORT KESTRIKE_T_PA
export KESTRIKE_SERVING_WINDOW_US KESTRIKE_REPORT_PERIOD_US KESTRIKE_CLOCK_ERROR_US
bash smoke.sh
bash campaign.sh head-frozen-exclusive-host
python3 -B analyze.py report "$EVIDENCE" "$BDF" "$VOLUME" /absolute/path/to/reports/measurement
```

Record the qualified bounds and why they apply to this host. Smoke tests six build/arm
combinations and a seventh run that restarts the B2 diagnostic against the
used volume. It verifies that the earlier lifetime files retain their digests.
The campaign verifies the comparison branch's head at the start and end of the
window. Freeze that head throughout the window. It records the deterministic
order before the first block, alternates ends in each block, and alternates
unlogged and log-open blocks. A failed block gets one full retry. An
unproven controller stop leaves the process and device held; stop the campaign
and use the cell's hardware custody procedure. Keep the recorded process and
buffers alive until the operator can prove DMA stopped. Run the analysis even
when a campaign with a saved schedule exits without completing, to preserve
the attempt record. If smoke refuses a gate, keep its logs and return the
refusal to the lead before running any blocks.

The driver takes its session from acknowledged local-store bumps. The store
keeps a distinct generation and namespace for each end, arm and format. It
preserves older records beneath `STATE/direct-store`. The real Register,
Acquire and Extended Report gate admits the medium before the public disk
adapter zeros the reserved root area. The driver requires `Unformatted` from
the product's two probes and calls `Volume::format`. The two RESET writes must
reach `Open` with the same new format ID. The driver writes one JSON line on a
successful run, with phase-specific counts and timings, each Register,
Acquire and Extended Report command ahead of the medium's admission with its
terminal status, and the SHA-256 of the assignment the release attach verified.
The check after each run prints one summary line: the gate, the format ID,
the acknowledged fills, the verified hits and both store-call counts. I/O time spans each
fill phase and each hit phase, with latencies from a request's first attempt to
acknowledgment or complete byte verification. Instruction figures cover only
timed phase work when the user-mode counter was available and counted without
multiplexing. The driver checks the warm-up and timed store counts separately.

The log-open arm names a checkpoint with no backing write. Acknowledged suffix
writes show the log ran. This arm has no published checkpoint and stands apart.

After the record and a proven stop, follow the runbook's release procedure using
the same binder and the other state directories named at bind:

```bash
python3 -B guard.py live "$BDF" "$VOLUME" "$STATE" "$EVIDENCE"
"$BIN_DIR/kestrike-bind" --release --state-dir "$STATE"
```

Keep the volume's lifetime records and release output. Include the runbook's
`--other-state-dir` arguments in the release command where applicable.
