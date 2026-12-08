#!/usr/bin/env python3
"""Local development maintenance; dry-run unless explicitly applied.
Preserve Cargo dependencies and all published/active binaries. The shared
incremental cache is disposable, but clearing it affects other projects' next build.
Never run this as root, against a production installation, or during a build.
"""
import argparse
import contextlib
import fcntl
import os
from pathlib import Path
import re
import shutil
import stat

PROJECT = Path(__file__).resolve().parents[2]
SHARED = Path.home() / '.cargo/build/laravel-rust/debug'
AGENT = PROJECT / 'crates/roxi-agent/target/intermediate/debug'
UID = os.getuid()
HASH = re.compile(r'[0-9a-f]{16}\Z')
BUILD_PROCESSES = {'cargo', 'rustc', 'rustdoc', 'ld.lld', 'cc1', 'cc1plus', 'clang', 'gcc'}


def require_owned_directory(path):
    if path.resolve(strict=True) != path:
        raise RuntimeError(f'Refusing noncanonical path: {path}')
    st = path.lstat()
    if not stat.S_ISDIR(st.st_mode) or st.st_uid != UID:
        raise RuntimeError(f'Refusing unowned directory: {path}')


def processes():
    live = set()
    for proc in Path('/proc').iterdir():
        if not proc.name.isdigit():
            continue
        try:
            if (proc / 'comm').read_text().strip() in BUILD_PROCESSES:
                raise RuntimeError('A compiler/build process is active; cleanup refused')
            st = (proc / 'exe').stat()
            live.add((st.st_dev, st.st_ino))
        except (FileNotFoundError, ProcessLookupError, PermissionError):
            continue
    return live


def owned_tree_size(path, live):
    """Return allocated bytes, or None if the tree has links or active files."""
    total = 0
    for root, dirs, files in os.walk(path, followlinks=False):
        for name in dirs + files:
            st = (Path(root) / name).lstat()
            if st.st_uid != UID or stat.S_ISLNK(st.st_mode):
                return None
            if stat.S_ISDIR(st.st_mode):
                continue
            if not stat.S_ISREG(st.st_mode) or st.st_nlink != 1 or (st.st_dev, st.st_ino) in live:
                return None
            total += st.st_blocks * 512
    return total


def package_candidates(base, package, bin_name, tests, live):
    root = base / 'build' / package
    if not root.exists():
        return
    require_owned_directory(root)
    for unit in sorted(root.iterdir()):
        if not HASH.fullmatch(unit.name) or unit.is_symlink() or not unit.is_dir():
            continue
        out = unit / 'out'
        if not out.is_dir() or out.is_symlink():
            continue
        # Only known test executables and old unpublished project binaries.
        expected = {f'{name}-{unit.name}' for name in tests} | {bin_name}
        if not any(f.name in expected and f.is_file() and not f.is_symlink() and f.stat().st_mode & 0o111 for f in out.iterdir()):
            continue
        size = owned_tree_size(unit, live)
        if size is not None:
            yield unit, size


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--apply', action='store_true', help='Remove selected unused generated artifacts')
    parser.add_argument('--shared-incremental', action='store_true', help='Also prune disposable shared incremental data (all projects)')
    args = parser.parse_args()
    if UID == 0:
        raise RuntimeError('Non-root development user required')
    with contextlib.ExitStack() as stack:
        for base in (SHARED, AGENT):
            require_owned_directory(base)
            fd = os.open(base / '.cargo-build-lock', os.O_RDWR | os.O_NOFOLLOW)
            stack.callback(os.close, fd)
            st = os.fstat(fd)
            if st.st_uid != UID or not stat.S_ISREG(st.st_mode):
                raise RuntimeError('Unexpected Cargo lock')
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        live = processes()
        server_tests = {p.stem for p in (PROJECT / 'tests').glob('*.rs')} | {'app', 'roxi_remote_commander'}
        agent_tests = {p.stem for p in (PROJECT / 'crates/roxi-agent/tests').glob('*.rs')} | {'roxi_agent'}
        candidates = list(package_candidates(SHARED, 'roxi-remote-commander', 'roxi_remote_commander', server_tests, live))
        candidates += list(package_candidates(AGENT, 'roxi-agent', 'roxi_agent', agent_tests, live))
        if args.shared_incremental:
            root = SHARED / 'incremental'
            require_owned_directory(root)
            for unit in sorted(root.iterdir()):
                if unit.is_symlink() or not unit.is_dir():
                    continue
                size = owned_tree_size(unit, live)
                if size is not None:
                    candidates.append((unit, size))
        total = sum(size for _, size in candidates)
        print(f'{"APPLY" if args.apply else "DRY RUN"}: {len(candidates)} unused cache units; estimated {total / 2**30:.2f} GiB', flush=True)
        if args.apply:
            live = processes()
            for path, _ in candidates:
                require_owned_directory(path)
                if owned_tree_size(path, live) is None:
                    raise RuntimeError(f'Artifact changed or became active: {path}')
                shutil.rmtree(path)
            print('Selected generated artifacts removed; dependency caches and published binaries preserved.', flush=True)


if __name__ == '__main__':
    main()
