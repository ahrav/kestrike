"""The read, walk and write guards that standing scripts load; the hit gate's commands run as `bash scripts/tool.sh hit-gate`."""

import itertools
import os
import stat
import tempfile
from pathlib import Path

READ_LIMIT = 1 << 30


class Refusal(Exception):
    pass


def read_file(path, what, limit=None):
    """The bytes of the regular file at `path`, at most `limit` of them (READ_LIMIT when the caller passes none), or a
    Refusal naming `what`. The size check reads the open descriptor before any byte of the file, so a file over the
    limit costs no read. The open never blocks, so a FIFO or device at the path is refused instead of read, and the
    read asks for the size the file had when opened plus one byte, so a file that grew after the check is refused
    instead of truncated."""
    try:
        descriptor = os.open(path, os.O_RDONLY | os.O_NONBLOCK | os.O_CLOEXEC)
    except (OSError, TypeError, ValueError) as error:
        raise Refusal(f"{what} {path!r} is unreadable: {error}") from error
    return read_open(descriptor, path, what, limit)


def read_open(descriptor, path, what, limit=None):
    """The bytes of the regular file open on `descriptor`, read as `read_file` reads them, its refusals naming `what`
    and `path`. A call whose own frame stands below the recursion limit closes the descriptor once, on return, on
    every refusal and on every exception raised inside its `try`: the handle that reads it leaves it open, so an
    exception raised while that handle is made or dropped reaches the caller as itself. An exception that a signal
    handler raises in this frame outside that `try` leaves the descriptor open: before the `try` is entered, and in
    the `finally` before `os.close` is called. A call whose own frame stands at the limit, the last depth
    admitted, which `sys.getrecursionlimit()` returns, leaves the descriptor open on CPython 3.9.25: each call that
    frame makes is refused, the close as the `os.fstat` before it, and the RecursionError reaches the caller. A close
    that fails changes no outcome, since the descriptor was only read."""
    if limit is None:
        limit = READ_LIMIT
    try:
        info = os.fstat(descriptor)
        if not stat.S_ISREG(info.st_mode):
            raise Refusal(f"{what} {path!r} is not a regular file")
        if info.st_size > limit:
            raise Refusal(f"{what} {path!r} exceeds {limit} bytes")
        with os.fdopen(descriptor, "rb", closefd=False) as file:
            data = file.read(info.st_size + 1)
    finally:
        # The close is called with no other call before it: one that failed, at the recursion limit or for memory,
        # would leave the descriptor open.
        try:
            os.close(descriptor)
        except OSError:
            pass
    if len(data) > info.st_size:
        raise Refusal(f"{what} {path!r} grew while it was read")
    return data


# The bounds of one `plain_tree` walk: the entries it lists and the directory depth below its root.
TREE_ENTRIES = 1 << 20
TREE_DEPTH = 64


def plain_tree(root, what):
    """Refuse, as a Refusal naming `what`, a `root` that is itself a symbolic link or no directory, or a tree under it
    that holds a directory that cannot be listed, an entry whose type cannot be read, a symbolic link, a special
    file, a regular file over READ_LIMIT bytes, the bound `read_file` reads a file under, more than TREE_ENTRIES
    entries or a directory deeper than TREE_DEPTH levels. The walk lists one directory at a time, at most one entry
    past the TREE_ENTRIES budget left, and reads each entry's type without following it."""
    root = Path(root)
    try:
        if not stat.S_ISDIR(os.lstat(root).st_mode):
            raise Refusal(f"{what} is a symbolic link or no directory")
    except OSError as error:
        raise Refusal(f"{what} cannot be read: {error}") from error
    pending, entries = [(root, 0)], 0
    while pending:
        directory, depth = pending.pop()
        try:
            with os.scandir(directory) as listing:
                found = list(itertools.islice(listing, TREE_ENTRIES - entries + 1))
        except OSError as error:
            raise Refusal(f"{what} holds a directory that cannot be listed: {error}") from error
        for entry in found:
            entries += 1
            name = str(Path(entry.path).relative_to(root))
            if entries > TREE_ENTRIES:
                raise Refusal(f"{what} holds more than {TREE_ENTRIES} entries")
            try:
                info = entry.stat(follow_symlinks=False)
            except OSError as error:
                raise Refusal(f"{what} holds {name!r}, whose type cannot be read: {error}") from error
            if stat.S_ISDIR(info.st_mode):
                if depth + 1 > TREE_DEPTH:
                    raise Refusal(f"{what} holds {name!r}, deeper than {TREE_DEPTH} levels")
                pending.append((Path(entry.path), depth + 1))
            elif not stat.S_ISREG(info.st_mode):
                raise Refusal(f"{what} holds {name!r}, a symbolic link or special file")
            elif info.st_size > READ_LIMIT:
                raise Refusal(f"{what} holds {name!r}, which exceeds {READ_LIMIT} bytes")


def write_receipt(path, text):
    """Replaces the regular file at `path`, or creates it, with `text` through a new sibling file synced before the
    rename. An existing entry that is not a regular file, a link included, is refused and left as it was, and so is a
    destination whose directory is a link. A link among the ancestors above that directory is part of the location the
    caller names and is followed. A path that holds a `..` step is refused before anything is created, so the directory
    is the last component the path names, the entry the link check reads, and the kernel and a fold of the path by text
    name one place for the sibling. The receipt takes the mode an ordinary create gets under the process umask."""
    target = Path(path)
    if ".." in target.parts:
        raise Refusal(f"--output {path!r} holds a `..` step; name the path without one")
    if target.parent.is_symlink():
        raise Refusal(f"--output {path!r} lies in {str(target.parent)!r}, a symbolic link")
    try:
        if not stat.S_ISREG(os.lstat(target).st_mode):
            raise Refusal(f"--output {path!r} names an existing entry that is not a regular file")
    except FileNotFoundError:
        pass
    descriptor, temporary = tempfile.mkstemp(dir=target.parent, prefix=f".{target.name}.")
    try:
        mask = os.umask(0)
        os.umask(mask)
        os.fchmod(descriptor, 0o666 & ~mask)
        with os.fdopen(descriptor, "w") as file:
            file.write(text)
            file.flush()
            os.fsync(file.fileno())
        os.replace(temporary, target)
    except BaseException:
        os.unlink(temporary)
        raise


if __name__ == "__main__":
    try:
        os.write(2, b"hit-gate.py: the commands run as bash scripts/tool.sh hit-gate\n")
    except OSError:
        pass
    raise SystemExit(2)
