//! Framed private socket with a fixed number of SCM_RIGHTS descriptors.
use crate::{Error, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
};
pub(in crate::process) const REQUEST_MAX: usize = 32768;
pub(in crate::process) const RESPONSE_MAX: usize = 410000;
pub(in crate::process) fn send_fds<const N: usize>(socket: &UnixStream, fds: [RawFd; N]) -> Result<()> {
    if !(2..=3).contains(&N) {
        return Err(Error::Isolation);
    }
    let mut byte = 1u8;
    let mut iov = libc::iovec {
        iov_base: (&mut byte as *mut u8).cast(),
        iov_len: 1,
    };
    // Aligned ancillary buffer, with zeroed padding.
    let mut control = [0usize; 8];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = unsafe { libc::CMSG_SPACE(std::mem::size_of_val(&fds) as u32) } as usize;
    unsafe {
        let c = libc::CMSG_FIRSTHDR(&msg);
        (*c).cmsg_level = libc::SOL_SOCKET;
        (*c).cmsg_type = libc::SCM_RIGHTS;
        (*c).cmsg_len = libc::CMSG_LEN(std::mem::size_of_val(&fds) as u32) as usize;
        for (i, fd) in fds.into_iter().enumerate() {
            std::ptr::write_unaligned(libc::CMSG_DATA(c).cast::<RawFd>().add(i), fd);
        }
        if libc::sendmsg(socket.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) != 1 {
            return Err(Error::Transport);
        }
    }
    Ok(())
}
pub(in crate::process) fn recv_fds<const N: usize>(socket: &UnixStream) -> Result<[OwnedFd; N]> {
    if !(2..=3).contains(&N) {
        return Err(Error::Isolation);
    }
    let mut byte = 0u8;
    let mut iov = libc::iovec {
        iov_base: (&mut byte as *mut u8).cast(),
        iov_len: 1,
    };
    let mut control = [0usize; 8];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = std::mem::size_of_val(&control);
    unsafe {
        let n = libc::recvmsg(socket.as_raw_fd(), &mut msg, libc::MSG_CMSG_CLOEXEC);
        if n != 1 {
            return Err(Error::Transport);
        }
        let mut received = Vec::new();
        let mut unexpected = false;
        let mut c = libc::CMSG_FIRSTHDR(&msg);
        while !c.is_null() {
            let base = libc::CMSG_LEN(0) as usize;
            if (*c).cmsg_level != libc::SOL_SOCKET || (*c).cmsg_type != libc::SCM_RIGHTS || (*c).cmsg_len < base {
                unexpected = true;
            } else {
                let bytes = (*c).cmsg_len - base;
                if bytes % std::mem::size_of::<RawFd>() != 0 {
                    unexpected = true;
                }
                for i in 0..bytes / std::mem::size_of::<RawFd>() {
                    let fd = std::ptr::read_unaligned(libc::CMSG_DATA(c).cast::<RawFd>().add(i));
                    received.push(OwnedFd::from_raw_fd(fd));
                }
            }
            c = libc::CMSG_NXTHDR(&msg, c);
        }
        if byte != 1 || unexpected || msg.msg_flags & (libc::MSG_CTRUNC | libc::MSG_TRUNC) != 0 || received.len() != N {
            return Err(Error::Isolation);
        }
        received.try_into().map_err(|_| Error::Isolation)
    }
}
pub(in crate::process) fn write_frame(socket: &mut impl Write, body: &impl Serialize, max: usize) -> Result<()> {
    let data = serde_json::to_vec(body).map_err(|_| Error::Invalid)?;
    if data.is_empty() || data.len() > max {
        return Err(Error::Capacity);
    }
    socket.write_all(&(data.len() as u32).to_be_bytes())?;
    socket.write_all(&data)?;
    Ok(())
}
pub(in crate::process) fn read_frame<T: DeserializeOwned>(
    socket: &mut impl Read,
    max: usize,
    mut check: impl FnMut() -> Result<()>,
) -> Result<T> {
    fn read(socket: &mut impl Read, mut buf: &mut [u8], check: &mut impl FnMut() -> Result<()>) -> Result<()> {
        while !buf.is_empty() {
            check()?;
            match socket.read(buf) {
                Ok(0) => return Err(Error::Transport),
                Ok(n) => buf = &mut buf[n..],
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }
    let mut len = [0; 4];
    read(socket, &mut len, &mut check)?;
    let len = u32::from_be_bytes(len) as usize;
    if len == 0 || len > max {
        return Err(Error::Capacity);
    }
    let mut data = vec![0; len];
    read(socket, &mut data, &mut check)?;
    serde_json::from_slice(&data).map_err(|_| Error::Invalid)
}
