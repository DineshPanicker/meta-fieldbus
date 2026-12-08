//! Modbus RTU scan-cycle master for the `/dev/modbus0` serdev driver.
//!
//! Module map (mirrors the C++23 version one to one):
//! - [`frame`] — CRC-16, request building, response parsing; `const fn`, no OS
//! - [`uapi`]  — `#[repr(C)]` copy of the driver's `struct modbus_record`
//! - [`port`]  — owns `/dev/modbus0`, one bounded request/response transaction
//! - [`gpio`]  — cycle-marker output via the GPIO character device (uAPI v2)
//! - [`rt`]    — `mlockall`, `SCHED_DEADLINE`, absolute-time periodic timer
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(missing_debug_implementations)]

pub mod frame;
pub mod gpio;
pub mod port;
pub mod rt;
pub mod uapi;
