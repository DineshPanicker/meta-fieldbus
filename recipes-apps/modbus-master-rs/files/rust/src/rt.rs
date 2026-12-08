//! Real-time plumbing: memory locking, `SCHED_DEADLINE`, absolute-time timer.

use std::io;
use std::time::Duration;

const SCHED_DEADLINE: u32 = 6;
const NS_PER_SEC: i64 = 1_000_000_000;

/// `struct sched_attr` from `<linux/sched/types.h>` (the kernel ABI; glibc 2.39
/// has no wrapper, and the `libc` crate is used only for the syscall number).
#[repr(C)]
#[derive(Default)]
struct SchedAttr {
    size: u32,
    sched_policy: u32,
    sched_flags: u64,
    sched_nice: i32,
    sched_priority: u32,
    sched_runtime: u64,
    sched_deadline: u64,
    sched_period: u64,
    sched_util_min: u32,
    sched_util_max: u32,
}
const _: () = assert!(core::mem::size_of::<SchedAttr>() == 56);

/// SCHED_DEADLINE reservation for the calling thread.
#[derive(Debug, Clone, Copy)]
pub struct DeadlineParams {
    /// CPU budget per period.
    pub runtime: Duration,
    /// Must finish this long after each release.
    pub deadline: Duration,
    /// Release interval.
    pub period: Duration,
}

/// `mlockall(MCL_CURRENT | MCL_FUTURE)`: no page faults once the loop runs.
pub fn lock_memory() -> io::Result<()> {
    // SAFETY: plain syscall with flag arguments, no pointers.
    if unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `sched_setattr(0, SCHED_DEADLINE, ...)` for the calling thread.
pub fn set_deadline(p: DeadlineParams) -> io::Result<()> {
    let attr = SchedAttr {
        size: core::mem::size_of::<SchedAttr>() as u32,
        sched_policy: SCHED_DEADLINE,
        sched_runtime: p.runtime.as_nanos() as u64,
        sched_deadline: p.deadline.as_nanos() as u64,
        sched_period: p.period.as_nanos() as u64,
        ..SchedAttr::default()
    };
    // SAFETY: pid 0 = calling thread; `attr` is a correctly sized sched_attr
    // that outlives the call; flags 0.
    let r = unsafe { libc::syscall(libc::SYS_sched_setattr, 0, &attr as *const SchedAttr, 0) };
    if r != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// time_t and c_long are i64 on arm64, i32 on 32-bit ARM: the casts are only
// redundant on 64-bit targets.
#[allow(clippy::unnecessary_cast)]
fn to_ns(t: &libc::timespec) -> i64 {
    t.tv_sec as i64 * NS_PER_SEC + t.tv_nsec as i64
}

fn monotonic() -> libc::timespec {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: valid out-pointer; CLOCK_MONOTONIC always exists on Linux.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t
}

/// `CLOCK_MONOTONIC` now, in nanoseconds.
pub fn now_ns() -> i64 {
    to_ns(&monotonic())
}

/// Wakes on absolute period boundaries of `CLOCK_MONOTONIC`.
///
/// Absolute deadlines do not drift: one late wake-up does not push every
/// later cycle back. `std::thread::sleep` is relative and gives no such
/// guarantee, so `clock_nanosleep(TIMER_ABSTIME)` is called directly.
#[derive(Debug)]
pub struct PeriodicTimer {
    period_ns: i64,
    next: libc::timespec,
}

impl PeriodicTimer {
    /// Start counting periods from now.
    pub fn new(period: Duration) -> Self {
        Self {
            period_ns: period.as_nanos() as i64,
            next: monotonic(),
        }
    }

    /// Sleep to the next boundary; return that boundary in ns so the caller
    /// can measure how late the wake-up actually was.
    pub fn wait_next(&mut self) -> i64 {
        let next_ns = to_ns(&self.next) + self.period_ns;
        self.next.tv_sec = (next_ns / NS_PER_SEC) as libc::time_t;
        self.next.tv_nsec = (next_ns % NS_PER_SEC) as libc::c_long;
        loop {
            // SAFETY: valid timespec; null remainder is allowed with TIMER_ABSTIME.
            // clock_nanosleep returns the error number directly (no errno).
            let r = unsafe {
                libc::clock_nanosleep(
                    libc::CLOCK_MONOTONIC,
                    libc::TIMER_ABSTIME,
                    &self.next,
                    core::ptr::null_mut(),
                )
            };
            if r != libc::EINTR {
                break;
            }
        }
        next_ns
    }
}
