//! Linux confinement for fixed, single-threaded native workspace workers.
//! Fail closed on unsupported architecture, Landlock or seccomp.
use crate::{Error, Result};
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
};
#[repr(C)]
struct Ruleset {
    fs: u64,
    net: u64,
}
#[repr(C, packed)]
struct PathRule {
    access: u64,
    parent: i32,
}
const READ: u64 = (1 << 2) | (1 << 3);
pub(in crate::process) fn landlock_abi() -> Result<i64> {
    let abi = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<u8>(), 0usize, 1u32) };
    if abi < 4 {
        return Err(Error::Isolation);
    }
    Ok(abi)
}
pub(in crate::process) fn apply(root: RawFd) -> Result<i64> {
    apply_policy(root, None, Policy::Read, None)
}

/// Separate policies for fixed read, create, file mutation and move operations.
/// No arbitrary code, truncation or execution; REFER is cross-parent move only.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::process) enum Policy {
    Read,
    Probe,
    List,
    FileMutation,
    CreateDirectory,
    Move,
}
pub(in crate::process) fn apply_probe(root: RawFd) -> Result<i64> {
    apply_policy(root, None, Policy::Probe, None)
}
pub(in crate::process) fn apply_listing(root: RawFd) -> Result<i64> {
    apply_policy(root, None, Policy::List, None)
}
pub(in crate::process) fn apply_mutation(root: RawFd, owner_lock: RawFd, policy: Policy) -> Result<i64> {
    if owner_lock <= 2 || owner_lock == root {
        return Err(Error::Isolation);
    }
    apply_policy(root, Some(owner_lock), policy, None)
}

pub(in crate::process) fn apply_move(source: RawFd, destination: Option<RawFd>, owner_lock: RawFd) -> Result<i64> {
    if owner_lock <= 2
        || source <= 2
        || owner_lock == source
        || destination.is_some_and(|fd| fd <= 2 || fd == source || fd == owner_lock)
    {
        return Err(Error::Isolation);
    }
    apply_policy(source, Some(owner_lock), Policy::Move, destination)
}
fn apply_policy(root: RawFd, owner_lock: Option<RawFd>, policy: Policy, destination: Option<RawFd>) -> Result<i64> {
    let abi = landlock_abi()?;
    // ABI 3 includes truncate; ABI 4 adds TCP bind/connect. Read workers
    // receive only READ. Only cross-parent moves receive REFER; all
    // policies deny TRUNCATE, EXECUTE and network.
    let attr = Ruleset {
        fs: (1 << 15) - 1,
        net: 3,
    };
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &attr,
            std::mem::size_of::<Ruleset>(),
            0u32,
        )
    };
    if fd < 0 {
        return Err(Error::Isolation);
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    let rule = PathRule {
        access: (if policy == Policy::Probe { 0 } else { READ })
            | match policy {
                Policy::Read | Policy::List | Policy::Probe => 0,
                Policy::FileMutation => (1 << 1) | (1 << 5) | (1 << 8),
                Policy::CreateDirectory => 1 << 7,
                Policy::Move => {
                    (1 << 4) | (1 << 5) | (1 << 7) | (1 << 8) | if destination.is_some() { 1 << 13 } else { 0 }
                }
            },
        parent: root,
    };
    if policy != Policy::Probe
        && unsafe { libc::syscall(libc::SYS_landlock_add_rule, fd.as_raw_fd(), 1u32, &rule, 0u32) } != 0
    {
        return Err(Error::Isolation);
    }
    if let Some(target) = destination {
        // Source has a superset of destination rights so REFER cannot
        // increase privileges of the relocated tree. Seccomp pins direction.
        let rule = PathRule {
            access: READ | (1 << 7) | (1 << 8) | (1 << 13),
            parent: target,
        };
        if unsafe { libc::syscall(libc::SYS_landlock_add_rule, fd.as_raw_fd(), 1u32, &rule, 0u32) } != 0 {
            return Err(Error::Isolation);
        }
    }
    if unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0
        || unsafe { libc::syscall(libc::SYS_landlock_restrict_self, fd.as_raw_fd(), 0u32) } != 0
    {
        return Err(Error::Isolation);
    }
    drop(fd);
    seccomp(
        owner_lock,
        policy,
        if policy == Policy::Move {
            Some((root, destination.unwrap_or(root)))
        } else {
            None
        },
    )?;
    Ok(abi)
}
#[cfg(target_arch = "x86_64")]
fn seccomp(owner_lock: Option<RawFd>, policy: Policy, move_fds: Option<(RawFd, RawFd)>) -> Result<()> {
    // Narrow allowlist for the reviewed read/search implementation and Rust
    // allocation/stdio. No clone/exec/socket/ptrace/ioctl or mutation syscalls.
    const LD: u16 = 0x20;
    const JEQ: u16 = 0x15;
    const RET: u16 = 0x06;
    const ALLOW: u32 = 0x7fff0000;
    const ERRNO: u32 = 0x00050000 | libc::EPERM as u32;
    let stmt = |code, k| libc::sock_filter { code, jt: 0, jf: 0, k };
    let jump = |k, jt, jf| libc::sock_filter { code: JEQ, jt, jf, k };
    let mut code = vec![stmt(LD, 4), jump(0xc000003e, 1, 0), stmt(RET, 0x80000000), stmt(LD, 0)];
    for nr in [libc::SYS_write, libc::SYS_writev] {
        code.push(jump(nr as u32, 0, 4));
        code.push(stmt(LD, 16)); // seccomp_data.args[0], low word
        if let Some(lock) = owner_lock {
            // The inherited store lock is never a mutation target.
            code.push(jump(lock as u32, 0, 1));
            code.push(stmt(RET, ERRNO));
            code.push(stmt(RET, ALLOW));
        } else {
            code.push(jump(0, 0, 1));
            code.push(stmt(RET, ALLOW));
            code.push(stmt(RET, ERRNO));
        }
    }
    if let Some((source, destination)) = move_fds {
        // Keep the numeric parent FD slots pinned until kernel process exit.
        // Otherwise close + open could reuse a permitted renameat2 dirfd.
        code.push(jump(libc::SYS_close as u32, 0, 6));
        code.push(stmt(LD, 16));
        code.push(jump(source as u32, 3, 0));
        code.push(jump(destination as u32, 2, 0));
        code.push(jump(owner_lock.ok_or(Error::Isolation)? as u32, 1, 0));
        code.push(stmt(RET, ALLOW));
        code.push(stmt(RET, ERRNO));
    }
    let syscalls = [
        libc::SYS_read,
        libc::SYS_readv,
        libc::SYS_close,
        libc::SYS_openat,
        libc::SYS_openat2,
        libc::SYS_fstat,
        libc::SYS_newfstatat,
        libc::SYS_statx,
        libc::SYS_lseek,
        libc::SYS_mprotect,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_brk,
        libc::SYS_madvise,
        libc::SYS_futex,
        libc::SYS_clock_gettime,
        libc::SYS_getrandom,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_exit,
        libc::SYS_exit_group,
        libc::SYS_sigaltstack,
    ];
    for nr in syscalls {
        if policy == Policy::Probe && matches!(nr, libc::SYS_openat | libc::SYS_openat2) {
            continue;
        }
        code.push(jump(nr as u32, 0, 1));
        code.push(stmt(RET, ALLOW));
    }
    if matches!(policy, Policy::List | Policy::Move) {
        code.push(jump(libc::SYS_getdents64 as u32, 0, 1));
        code.push(stmt(RET, ALLOW));
    }
    // mmap's fifth argument is the FD. Anonymous allocation remains allowed.
    if let Some(lock) = owner_lock {
        code.push(jump(libc::SYS_mmap as u32, 0, 4));
        code.push(stmt(LD, 48));
        code.push(jump(lock as u32, 0, 1));
        code.push(stmt(RET, ERRNO));
        code.push(stmt(RET, ALLOW));
    } else {
        code.push(jump(libc::SYS_mmap as u32, 0, 1));
        code.push(stmt(RET, ALLOW));
    }
    if let Some(lock) = owner_lock {
        // Do not duplicate, unlock, chmod, or sync the inherited owner lock.
        // The fixed implementation uses fcntl only to clone directory FDs.
        let guarded: &[i64] = if policy == Policy::Move {
            &[libc::SYS_flock, libc::SYS_fsync]
        } else {
            &[libc::SYS_fcntl, libc::SYS_flock, libc::SYS_fchmod, libc::SYS_fsync]
        };
        for &nr in guarded {
            code.push(jump(nr as u32, 0, 4));
            code.push(stmt(LD, 16));
            code.push(jump(lock as u32, 0, 1));
            code.push(stmt(RET, ERRNO));
            code.push(stmt(RET, ALLOW));
        }
        if policy == Policy::Move {
            let (source, destination) = move_fds.ok_or(Error::Isolation)?;
            // Only renameat2(source_fd, leaf, destination_fd, leaf, NOREPLACE).
            // dirfd arguments and flags are kernel 32-bit values.
            code.push(jump(libc::SYS_renameat2 as u32, 0, 8));
            code.push(stmt(LD, 16));
            code.push(jump(source as u32, 0, 5));
            code.push(stmt(LD, 32));
            code.push(jump(destination as u32, 0, 3));
            code.push(stmt(LD, 48));
            code.push(jump(libc::RENAME_NOREPLACE as u32, 0, 1));
            code.push(stmt(RET, ALLOW));
            code.push(stmt(RET, ERRNO));
        }
        let additional: &[i64] = match policy {
            Policy::FileMutation => &[
                libc::SYS_flistxattr,
                libc::SYS_renameat2,
                libc::SYS_linkat,
                libc::SYS_unlinkat,
                libc::SYS_geteuid,
            ],
            Policy::CreateDirectory => &[libc::SYS_mkdirat, libc::SYS_geteuid],
            Policy::Move => &[libc::SYS_geteuid],
            _ => &[],
        };
        for &nr in additional {
            code.push(jump(nr as u32, 0, 1));
            code.push(stmt(RET, ALLOW));
        }
    }
    code.push(stmt(RET, ERRNO));
    let prog = libc::sock_fprog {
        len: code.len() as u16,
        filter: code.as_mut_ptr(),
    };
    if unsafe { libc::syscall(libc::SYS_seccomp, 1u32, 0u32, &prog) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    Ok(())
}
#[cfg(not(target_arch = "x86_64"))]
fn seccomp(_owner_lock: Option<RawFd>, _policy: Policy, _move_fds: Option<(RawFd, RawFd)>) -> Result<()> {
    Err(Error::Isolation)
}
