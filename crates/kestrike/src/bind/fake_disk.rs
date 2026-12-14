//! The fixture kernel's block devices: each namespace's soft block size and
//! its open files, which set that size as the kernel does.
//!
//! An open that finds no open file of the namespace and none of its
//! partitions sets the soft block size to the first open's size, and no
//! other open changes it. The open files are of two kinds. Those outside
//! the binder are the ones a case stands with [`hold_open`]: one entry of
//! the fixture tree each, which no descriptor table of the fixture's
//! process table shows, so the check's walk reads none of them. The
//! binder's own are the descriptors of the process that drives this
//! kernel, counted while they stay open.
//!
//! What a killed binder leaves is what the kernel would keep: the size, in
//! `blockdev/<namespace>/size` of the tree, and the open files outside the
//! binder, under `blockdev/<namespace>/open`. Its own descriptors end with
//! it, so a kernel built over the tree by another process counts none of
//! them.

use std::cell::{Cell, RefCell};
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::fixture::Action;
use super::host::Host;

/// Where the one reference to an open file outside the binder stands.
#[derive(Clone, Copy, Debug)]
pub(super) enum Reference {
    /// A descriptor of a table the kernel copied for a fork child that the
    /// host has yet to enter; the parent's descriptor is closed.
    ForkChild,
    /// A descriptor queued on a socket pair, sent and not received; the
    /// sender's descriptor is closed.
    InFlight,
    /// A ring's registered file, its descriptor closed.
    Registered,
    /// A mapping, its descriptor closed.
    Mapping,
}

/// The directory of the tree under `host` that holds what the kernel keeps
/// of `namespace`.
fn kept(host: &Host, namespace: &str) -> PathBuf {
    host.root.join("blockdev").join(namespace)
}

/// Stands an open file of `device`, which is `namespace` or one of its
/// partitions, outside the binder, with its one reference where
/// `reference` says. Returns the file's entry; removing it releases the
/// file.
pub(super) fn hold_open(
    host: &Host,
    namespace: &str,
    device: &str,
    reference: Reference,
) -> PathBuf {
    let open = kept(host, namespace).join("open");
    fs::create_dir_all(&open).unwrap();
    let entry = open.join(fs::read_dir(&open).unwrap().count().to_string());
    fs::write(&entry, format!("{device} {reference:?}\n")).unwrap();
    entry
}

/// The open files of `namespace` and its partitions outside the binder.
pub(super) fn outside(host: &Host, namespace: &str) -> usize {
    fs::read_dir(kept(host, namespace).join("open")).map_or(0, Iterator::count)
}

/// The logical block size and the size in bytes sysfs states for
/// `namespace`.
fn geometry_of(host: &Host, namespace: &str) -> (u32, u64) {
    let (controller, _) = namespace.rsplit_once('n').unwrap();
    let entry = host.sys.join("class/nvme").join(controller).join(namespace);
    let number = |file: &str| -> u64 {
        let text = fs::read_to_string(entry.join(file)).unwrap();
        text.trim().parse().unwrap()
    };
    let logical = u32::try_from(number("queue/logical_block_size")).unwrap();
    (logical, number("size") * 512)
}

/// The size a first open of `namespace` sets: the greatest power of two,
/// from the logical block size up to the page size, that divides the
/// device's size.
pub(super) fn first_size(host: &Host, namespace: &str) -> u32 {
    let (logical, bytes) = geometry_of(host, namespace);
    // SAFETY: `sysconf` reads a constant of the running system.
    let page = u32::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap();
    let divides = if bytes == 0 {
        page
    } else {
        1 << bytes.trailing_zeros().min(31)
    };
    divides.min(page).max(logical)
}

/// The soft block size of `namespace`: the size a request set, which the
/// tree keeps until an open that finds no open file, or the first open's.
pub(super) fn soft_size(host: &Host, namespace: &str) -> u32 {
    fs::read_to_string(kept(host, namespace).join("size")).map_or_else(
        |_| first_size(host, namespace),
        |text| text.trim().parse().unwrap(),
    )
}

/// A node's identity: its file system and its inode.
type Node = (u64, u64);

/// One open file of the binder: its descriptor, its node, the namespace it
/// counts on, and whether it holds the claim.
struct Own {
    fd: RawFd,
    node: Node,
    namespace: String,
    claim: bool,
}

/// The block devices of a [`FakeKernel`](super::fixture::FakeKernel).
pub(super) struct Disks {
    host: Host,
    own: RefCell<Vec<Own>>,
    /// Each namespace's and partition's node, with its namespace.
    nodes: RefCell<Option<Vec<(Node, String)>>>,
    /// Every device call in order: `geometry`, `size`, `set`, `open`,
    /// `claim` or `sync`, then the device's name, then a set's size.
    pub(super) calls: RefCell<Vec<String>>,
    /// The device calls, by their place in `calls`, that fail, each with
    /// the error number it fails with.
    pub(super) fail: RefCell<Vec<(usize, i32)>>,
    /// An action run once, before the device call at this place in `calls`
    /// takes effect and behind its entries in `calls` and the log.
    pub(super) before_call: RefCell<Option<(usize, Action)>>,
    /// The logical block size the device answers with in place of the one
    /// sysfs states.
    pub(super) logical: Cell<Option<u32>>,
    /// Whether the process holds `CAP_SYS_ADMIN`, which a set of the size
    /// takes.
    pub(super) privileged: Cell<bool>,
    /// A kernel without the rule: every open sets the first open's size.
    pub(super) every_open_resets: Cell<bool>,
    /// For each `unbind` write of the `nvme` driver, the open files outside
    /// the binder that stood on the controller's namespace at the write.
    pub(super) outside_at_unbind: RefCell<Vec<usize>>,
    /// A file every device call is appended to as `device <call>` before it
    /// takes effect, so a parent reads the calls of a child it killed.
    pub(super) log: RefCell<Option<File>>,
}

impl Disks {
    pub(super) fn new(host: &Host) -> Self {
        Self {
            host: host.clone(),
            own: RefCell::new(Vec::new()),
            nodes: RefCell::new(None),
            calls: RefCell::new(Vec::new()),
            fail: RefCell::new(Vec::new()),
            logical: Cell::new(None),
            before_call: RefCell::new(None),
            privileged: Cell::new(true),
            every_open_resets: Cell::new(false),
            outside_at_unbind: RefCell::new(Vec::new()),
            log: RefCell::new(None),
        }
    }

    /// The namespace whose node, or whose partition's node, is the file
    /// with identity `node`. The nodes are those the tree held when this
    /// kernel first looked, so a file a case puts at a node's path later is
    /// no device.
    fn namespace_of(&self, node: Node) -> Option<String> {
        let mut nodes = self.nodes.borrow_mut();
        let nodes = nodes.get_or_insert_with(|| {
            let named =
                |entry: io::Result<fs::DirEntry>| entry.unwrap().file_name().into_string().unwrap();
            let block = self.host.sys.join("block");
            let mut nodes = Vec::new();
            for namespace in fs::read_dir(&block).unwrap().map(named) {
                let partitions = fs::read_dir(block.join(&namespace)).unwrap().map(named);
                for name in partitions.chain([namespace.clone()]) {
                    if let Ok(meta) = fs::metadata(self.host.dev.join(name)) {
                        nodes.push(((meta.dev(), meta.ino()), namespace.clone()));
                    }
                }
            }
            nodes
        });
        let found = nodes.iter().find(|(identity, _)| *identity == node);
        found.map(|(_, namespace)| namespace.clone())
    }

    /// Forgets each descriptor of the binder that no longer is the open
    /// file it was noted as: a closed one, or one whose number another
    /// file took.
    fn prune(&self) {
        self.own.borrow_mut().retain(|own| {
            fs::metadata(format!("/proc/self/fd/{}", own.fd))
                .is_ok_and(|meta| (meta.dev(), meta.ino()) == own.node)
        });
    }

    /// Notes `file` as an open file of the binder where it is a device's
    /// and not yet noted, and applies the kernel's rule to that open: it
    /// sets the first open's size where no other open file stands.
    /// `claim` says whether an open this kernel made took the claim; a
    /// descriptor the binder opened itself is its check's claim. Returns
    /// the namespace.
    fn noted(&self, file: &File, claim: Option<bool>) -> Option<String> {
        self.prune();
        let fd = file.as_raw_fd();
        // A noted descriptor stays the device's whatever its node's path
        // names by now.
        if let Some(own) = self.own.borrow().iter().find(|own| own.fd == fd) {
            return Some(own.namespace.clone());
        }
        let meta = file.metadata().unwrap();
        let node = (meta.dev(), meta.ino());
        let namespace = self.namespace_of(node)?;
        let mine = self
            .own
            .borrow()
            .iter()
            .filter(|own| own.namespace == namespace)
            .count();
        if self.every_open_resets.get() || mine + outside(&self.host, &namespace) == 0 {
            let _ = fs::remove_file(kept(&self.host, &namespace).join("size"));
        }
        self.own.borrow_mut().push(Own {
            fd,
            node,
            namespace: namespace.clone(),
            claim: claim.unwrap_or(true),
        });
        Some(namespace)
    }

    /// Enters `call` in `calls` and the log, runs the action due before
    /// it, and fails it where a case says so.
    fn enter(&self, call: String) -> io::Result<()> {
        let at = self.calls.borrow().len();
        if let Some(log) = self.log.borrow_mut().as_mut() {
            log.write_all(format!("device {call}\n").as_bytes())
                .unwrap();
        }
        self.calls.borrow_mut().push(call);
        let due = self
            .before_call
            .borrow()
            .as_ref()
            .is_some_and(|(place, _)| *place == at);
        if due && let Some((_, action)) = self.before_call.take() {
            action();
        }
        match self.fail.borrow().iter().find(|(place, _)| *place == at) {
            Some(&(_, errno)) => Err(io::Error::from_raw_os_error(errno)),
            None => Ok(()),
        }
    }

    /// The namespace `device` is open on, for a request a block device
    /// alone answers.
    fn device(&self, device: &File) -> io::Result<String> {
        self.noted(device, None)
            .ok_or_else(|| io::Error::from_raw_os_error(libc::ENOTTY))
    }
}

impl Disks {
    /// Opens `node` as the kernel opens any file, and counts the open file
    /// where `node` is a device's.
    pub(super) fn open(&self, node: &Path, claim: bool) -> io::Result<File> {
        self.prune();
        let name = node.file_name().unwrap().to_str().unwrap();
        self.enter(format!("{} {name}", if claim { "claim" } else { "open" }))?;
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(node)?;
        self.noted(&file, Some(claim));
        Ok(file)
    }

    pub(super) fn geometry(&self, device: &File) -> io::Result<(u32, u64)> {
        let namespace = self.device(device)?;
        self.enter(format!("geometry {namespace}"))?;
        let (logical, bytes) = geometry_of(&self.host, &namespace);
        Ok((self.logical.get().unwrap_or(logical), bytes))
    }

    pub(super) fn size(&self, device: &File) -> io::Result<u32> {
        let namespace = self.device(device)?;
        self.enter(format!("size {namespace}"))?;
        Ok(soft_size(&self.host, &namespace))
    }

    /// Sets the size for a process with `CAP_SYS_ADMIN`, through a
    /// descriptor that holds the claim, to a power of two from the logical
    /// block size to 64 KiB. A set through a descriptor without the claim
    /// answers `EINVAL` here; the kernel takes it while no other holder
    /// claims the device.
    pub(super) fn set_size(&self, device: &File, size: u32) -> io::Result<()> {
        let namespace = self.device(device)?;
        self.enter(format!("set {namespace} {size}"))?;
        if !self.privileged.get() {
            return Err(io::Error::from_raw_os_error(libc::EACCES));
        }
        let fd = device.as_raw_fd();
        let claims = self
            .own
            .borrow()
            .iter()
            .any(|own| own.fd == fd && own.claim);
        let (logical, _) = geometry_of(&self.host, &namespace);
        if !claims || !size.is_power_of_two() || size < logical || size > 65536 {
            return Err(io::Error::from_raw_os_error(libc::EINVAL));
        }
        fs::create_dir_all(kept(&self.host, &namespace))?;
        fs::write(
            kept(&self.host, &namespace).join("size"),
            format!("{size}\n"),
        )
    }

    pub(super) fn sync(&self, device: &File) -> io::Result<()> {
        let namespace = self.device(device)?;
        self.enter(format!("sync {namespace}"))
    }

    /// Notes the open files outside the binder on the namespaces of the
    /// controller at `bdf`, as its `nvme` driver is told to leave it.
    pub(super) fn unbound(&self, bdf: &str) {
        let controllers = fs::read_dir(self.host.sys.join("class/nvme")).unwrap();
        let standing = controllers
            .map(|entry| entry.unwrap())
            .filter(|entry| {
                fs::read_link(entry.path().join("device"))
                    .is_ok_and(|device| device.file_name().is_some_and(|name| name == bdf))
            })
            .map(|entry| {
                let controller = entry.file_name().into_string().unwrap();
                outside(&self.host, &format!("{controller}n1"))
            })
            .sum();
        self.outside_at_unbind.borrow_mut().push(standing);
    }
}
