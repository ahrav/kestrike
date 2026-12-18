# Kestrike

<img src="docs/assets/kestrike-logo.svg" alt="Kestrike mascot: a kestrel in flight carrying a cache" width="360">

Kestrike is a hardware-oriented cache that stores objects on a block device.

## Building

Kestrike has no releases. A host runs binaries built from a checkout of `main`, in two steps: the
native install, then the workspace.

### The native install

The cache links SPDK v25.05.1, its bundled DPDK 25.03.0 and the patches under
`crates/spdk-sys/native/patches/` statically. Build that install once on the build host:

```sh
crates/spdk-sys/native/install.sh build PREFIX
```

PREFIX is an absolute path that is absent or empty and that the user who runs the script owns, as
`$HOME/spdk-v25.05.1`. For a PREFIX under a root-owned directory, root first runs
`mkdir -m 0755 -- PREFIX` and `chown -h -- USER PREFIX`. The script refuses `/usr/local`, which holds
other entries. It needs `git`, a C compiler, `make`, `meson`, `ninja`, `pkg-config`, `pip`, network access
to the SPDK repository and the Python package index, and the development packages of libnuma, libuuid,
libaio and OpenSSL: on Amazon Linux 2023 `numactl-devel`, `libuuid-devel`, `libaio-devel` and
`openssl-devel`. It starts a tool through `scripts/tool.sh`, which asks `rustup` for the toolchain that
`.github/workflows/agent-checks.yml` pins as `STABLE`, under that name: `rustup toolchain install 1.99.0`
installs it.

Where the host's Python already holds the `spdk` package, as on a host with an SPDK install under
`/usr/local`, the script's `make install` ends with pip's `Permission denied` on that package. Name a
pip file that leaves the installed package in place, and run the build again:

```sh
printf '[install]\nignore-installed = true\n' > "$HOME/pip-spdk.conf"
PIP_CONFIG_FILE="$HOME/pip-spdk.conf" crates/spdk-sys/native/install.sh build PREFIX
```

"Prerequisite install" in `crates/spdk-sys/src/lib.rs` gives the build by hand from the SPDK tree and
the installs of the other targets.

### The binaries

```sh
SPDK_PKG_CONFIG_PATH=PREFIX/lib/pkgconfig \
  cargo build --release -p kestrike --bins -p kestrike-reconciler -p kestrike-aws
```

This writes `kestrike-bind`, `kestrike-client`, `kestrike-inspect`, `kestrike-soak`,
`kestrike-reconciler` and `kestrike-owner` under `target/release/`. With the variable unset the build
reads `/usr/local/lib/pkgconfig`. Run Cargo from inside the checkout, with `RUSTFLAGS` unset. A
refusal of the native crate's build script opens with `spdk-sys needs the SPDK v25.05.1 install` and
ends with what the script found.

Build the install again whenever `crates/spdk-sys/native/patches/` changes. The build script checks
two of the three patches by their symbols; an install that lacks the patch of the ENA driver links
with no message.

### The host that runs the binaries

`kestrike-owner` loads the C library and `libgcc_s.so.1`. Each other binary also loads `libnuma.so.1`,
`libuuid.so.1`, `libssl.so.3` and `libcrypto.so.3`; on Amazon Linux 2023 the packages
`numactl-libs`, `libuuid` and `openssl-libs` hold them. The install compiles for the build host's
CPU, so build on the instance type that runs the binaries.
