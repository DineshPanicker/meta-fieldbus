//! One output line via the GPIO character device (uAPI v2).
//!
//! Offsets are chip-relative, so BCM27 is offset 27 on `/dev/gpiochip0`
//! whatever global base (512 since kernel 6.6) the GPIO subsystem assigned.
//!
//! The `libc` crate does not define the GPIO uAPI, so the structs from
//! `<linux/gpio.h>` are mirrored here with `#[repr(C)]`, and the compile-time
//! assertions below pin their sizes and ioctl numbers to the C header's.

use std::fs::OpenOptions;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

const GPIO_V2_LINES_MAX: usize = 64;
const GPIO_MAX_NAME_SIZE: usize = 32;
const GPIO_V2_LINE_NUM_ATTRS_MAX: usize = 10;
const GPIO_V2_LINE_FLAG_OUTPUT: u64 = 1 << 3;

/// `struct gpio_v2_line_attribute`: id + padding + a 64-bit union.
#[repr(C)]
#[derive(Clone, Copy)]
struct LineAttribute {
    id: u32,
    padding: u32,
    value: u64, // union { flags; values; debounce_period_us }
}

/// `struct gpio_v2_line_config_attribute`.
#[repr(C)]
#[derive(Clone, Copy)]
struct LineConfigAttribute {
    attr: LineAttribute,
    mask: u64,
}

/// `struct gpio_v2_line_config`.
#[repr(C)]
#[derive(Clone, Copy)]
struct LineConfig {
    flags: u64,
    num_attrs: u32,
    padding: [u32; 5],
    attrs: [LineConfigAttribute; GPIO_V2_LINE_NUM_ATTRS_MAX],
}

/// `struct gpio_v2_line_request`.
#[repr(C)]
#[derive(Clone, Copy)]
struct LineRequest {
    offsets: [u32; GPIO_V2_LINES_MAX],
    consumer: [u8; GPIO_MAX_NAME_SIZE],
    config: LineConfig,
    num_lines: u32,
    event_buffer_size: u32,
    padding: [u32; 5],
    fd: i32,
}

/// `struct gpio_v2_line_values`.
#[repr(C)]
struct LineValues {
    bits: u64,
    mask: u64,
}

// Sizes as printed by sizeof() against <linux/gpio.h>.
const _: () = assert!(core::mem::size_of::<LineConfig>() == 272);
const _: () = assert!(core::mem::size_of::<LineRequest>() == 592);
const _: () = assert!(core::mem::size_of::<LineValues>() == 16);

/// `_IOWR(type, nr, size)` from `<asm-generic/ioctl.h>` (arm64 and x86-64 alike).
const fn iowr(ty: u32, nr: u32, size: usize) -> u32 {
    const IOC_READ_WRITE: u32 = 3;
    (IOC_READ_WRITE << 30) | ((size as u32) << 16) | (ty << 8) | nr
}

const GPIO_V2_GET_LINE_IOCTL: u32 = iowr(0xB4, 0x07, core::mem::size_of::<LineRequest>());
const GPIO_V2_LINE_SET_VALUES_IOCTL: u32 = iowr(0xB4, 0x0F, core::mem::size_of::<LineValues>());
const _: () = assert!(GPIO_V2_GET_LINE_IOCTL == 0xC250_B407);
const _: () = assert!(GPIO_V2_LINE_SET_VALUES_IOCTL == 0xC010_B40F);

/// A requested output line. Dropping it closes the line fd, which hands the
/// line back to the kernel.
#[derive(Debug)]
pub struct GpioLine {
    line: OwnedFd,
}

impl GpioLine {
    /// Request `offset` on `chip_path` as an output, initially low.
    pub fn request_output(chip_path: &str, offset: u32, consumer: &str) -> io::Result<Self> {
        let chip = OpenOptions::new().read(true).write(true).open(chip_path)?;

        // SAFETY: LineRequest is plain integers and arrays of integers, for
        // which all-zero bytes are a valid value (and what the kernel expects
        // in every field we do not set).
        let mut req: LineRequest = unsafe { core::mem::zeroed() };
        req.offsets[0] = offset;
        req.num_lines = 1;
        req.config.flags = GPIO_V2_LINE_FLAG_OUTPUT;
        let name = consumer.as_bytes();
        let n = name.len().min(GPIO_MAX_NAME_SIZE - 1); // keep the NUL terminator
        req.consumer[..n].copy_from_slice(&name[..n]);

        // SAFETY: `chip` is an open gpiochip fd, `req` is a correctly laid out
        // gpio_v2_line_request (size checked above) that lives across the call.
        let r = unsafe { libc::ioctl(chip.as_raw_fd(), GPIO_V2_GET_LINE_IOCTL as _, &mut req) };
        if r < 0 {
            return Err(io::Error::last_os_error());
        }

        // SAFETY: on success the kernel stored a new, open fd in req.fd that
        // nothing else owns; OwnedFd takes ownership and will close it.
        let line = unsafe { OwnedFd::from_raw_fd(req.fd) };
        let gpio = Self { line };
        gpio.set(false);
        Ok(gpio) // `chip` is closed here; the line fd stays valid on its own
    }

    /// Drive the line. One ioctl, no allocation: safe in the RT loop.
    pub fn set(&self, high: bool) {
        let mut v = LineValues {
            bits: u64::from(high),
            mask: 1,
        };
        // SAFETY: valid line fd and a correctly laid out gpio_v2_line_values.
        // The result is ignored on purpose: the marker is best-effort and must
        // not disturb the cycle.
        let _ = unsafe {
            libc::ioctl(
                self.line.as_raw_fd(),
                GPIO_V2_LINE_SET_VALUES_IOCTL as _,
                &mut v,
            )
        };
    }
}
