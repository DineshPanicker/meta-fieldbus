//! Owns `/dev/modbus0` and runs one bounded request/response transaction.

use crate::uapi::{ModbusRecord, MODBUS_MAX_ADU, RECORD_HEADER};
use core::fmt;
use std::fs::OpenOptions;
use std::io;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::time::Duration;

/// Why a transaction produced no usable reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortError {
    /// Request not fully handed to the driver.
    WriteFailed,
    /// No reply within the deadline.
    Timeout,
    /// `ppoll()` itself failed.
    PollFailed,
    /// `read()` failed after `ppoll()` reported data.
    ReadFailed,
    /// `read()` returned less than the record claims to hold.
    ShortRecord,
}

impl fmt::Display for PortError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::WriteFailed => "write failed",
            Self::Timeout => "reply timeout",
            Self::PollFailed => "ppoll failed",
            Self::ReadFailed => "read failed",
            Self::ShortRecord => "short record",
        };
        f.write_str(s)
    }
}

/// `/dev/modbus0`, opened non-blocking.
///
/// `OwnedFd` is the standard library's RAII file descriptor: it closes on
/// drop and cannot be copied. It is what `UniqueFd` is in the C++ version.
#[derive(Debug)]
pub struct ModbusPort {
    fd: OwnedFd,
    stale: u32,
}

impl ModbusPort {
    /// Open the driver node. `O_NONBLOCK` so `drain()` can never sleep; the
    /// driver's `read()` must return `-EAGAIN` on an empty kfifo for that.
    /// (The standard library adds `O_CLOEXEC` by itself.)
    pub fn open(path: &str) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        Ok(Self::adopt(file.into()))
    }

    /// Adopt an already-open, non-blocking descriptor (used by the tests,
    /// which put a datagram socket where the driver would be).
    pub fn adopt(fd: OwnedFd) -> Self {
        Self { fd, stale: 0 }
    }

    /// Late replies thrown away by `drain()` so far.
    pub fn stale_drained(&self) -> u32 {
        self.stale
    }

    fn read_record(&self, rec: &mut ModbusRecord) -> isize {
        // SAFETY: `rec` is a valid, exclusively borrowed ModbusRecord of
        // exactly size_of::<ModbusRecord>() bytes; the kernel writes at most
        // that many bytes into it. ModbusRecord is plain integers, so any
        // byte pattern the kernel writes is a valid value.
        unsafe {
            libc::read(
                self.fd.as_raw_fd(),
                (rec as *mut ModbusRecord).cast::<libc::c_void>(),
                core::mem::size_of::<ModbusRecord>(),
            )
        }
    }

    /// Throw away records left over from earlier, timed-out cycles.
    fn drain(&mut self) {
        let mut junk = ModbusRecord::zeroed();
        while self.read_record(&mut junk) > 0 {
            self.stale += 1; // stops at EAGAIN (n == -1)
        }
    }

    /// Drain, send `request`, wait at most `timeout`, read one record into `reply`.
    ///
    /// `reply` is caller-owned so nothing is allocated per cycle.
    pub fn transact(
        &mut self,
        request: &[u8],
        timeout: Duration,
        reply: &mut ModbusRecord,
    ) -> Result<(), PortError> {
        // A reply that arrived after the previous cycle gave up must not be
        // taken as the answer to this request.
        self.drain();

        // SAFETY: pointer and length come from a valid slice that outlives the call.
        let w = unsafe { libc::write(self.fd.as_raw_fd(), request.as_ptr().cast(), request.len()) };
        if w != request.len() as isize {
            return Err(PortError::WriteFailed);
        }

        let mut pfd = libc::pollfd {
            fd: self.fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let to = libc::timespec {
            tv_sec: timeout.as_secs() as libc::time_t,
            tv_nsec: timeout.subsec_nanos() as libc::c_long,
        };
        // SAFETY: one valid pollfd, a valid timespec, and a null signal mask
        // (meaning: leave the mask unchanged), all live for the whole call.
        let r = unsafe { libc::ppoll(&mut pfd, 1, &to, core::ptr::null()) };
        if r == 0 {
            return Err(PortError::Timeout);
        }
        if r < 0 {
            return Err(PortError::PollFailed);
        }

        let n = self.read_record(reply);
        if n < 0 {
            return Err(PortError::ReadFailed);
        }
        let n = n as usize;
        let len = reply.len as usize;
        if n < RECORD_HEADER || len > MODBUS_MAX_ADU || n < RECORD_HEADER + len {
            return Err(PortError::ShortRecord);
        }
        Ok(())
    }
}
