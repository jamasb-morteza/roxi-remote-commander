//! Linux confinement for the fixed, single-threaded native read worker.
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
pub(super) fn landlock_abi() -> Result<i64> {
    let abi = unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, std::ptr::null::<u8>(), 0usize, 1u32) };
    if abi < 4 {
        return Err(Error::Isolation);
    }
    Ok(abi)
}
pub(super) fn apply(root: RawFd) -> Result<i64> {
    let abi = landlock_abi()?;
    // ABI 3 includes truncate; ABI 4 adds TCP bind/connect. No write or
    // execute permission is granted anywhere, and no network rules exist.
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
        access: READ,
        parent: root,
    };
    if unsafe { libc::syscall(libc::SYS_landlock_add_rule, fd.as_raw_fd(), 1u32, &rule, 0u32) } != 0
        || unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0
        || unsafe { libc::syscall(libc::SYS_landlock_restrict_self, fd.as_raw_fd(), 0u32) } != 0
    {
        return Err(Error::Isolation);
    }
    drop(fd);
    seccomp()?;
    Ok(abi)
}
#[cfg(target_arch = "x86_64")]
fn seccomp() -> Result<()> {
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
        code.push(jump(0, 0, 1));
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
        libc::SYS_mmap,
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
        code.push(jump(nr as u32, 0, 1));
        code.push(stmt(RET, ALLOW));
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
fn seccomp() -> Result<()> {
    Err(Error::Isolation)
}
