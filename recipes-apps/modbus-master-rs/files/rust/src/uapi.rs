//! Rust mirror of `include/modbus_uapi.h`.
//!
//! `#[repr(C)]` makes the compiler lay the fields out exactly as a C compiler
//! would. Without it Rust is free to reorder fields.

/// Largest RTU frame the driver will hand to userspace.
pub const MODBUS_MAX_ADU: usize = 256;

/// One complete, CRC-checked frame as returned by one `read()` on `/dev/modbus0`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ModbusRecord {
    /// `ktime_get_ns()` when the t3.5 silence timer closed the frame.
    pub ts_ns: u64,
    /// Valid bytes in `data`.
    pub len: u32,
    /// The frame, CRC included.
    pub data: [u8; MODBUS_MAX_ADU],
}

/// Byte offset of `data`: what `read()` must return at the very least.
pub const RECORD_HEADER: usize = 12;

// 8 + 4 + 256 = 268 bytes of fields, padded to 272 for the u64's alignment.
const _: () = assert!(core::mem::size_of::<ModbusRecord>() == 272);
const _: () = assert!(core::mem::align_of::<ModbusRecord>() == 8);
// Field offsets are checked in the test below. `core::mem::offset_of!` would
// do it at compile time, but it is stable only since Rust 1.77 and Yocto
// scarthgap ships 1.75.

impl ModbusRecord {
    /// An all-zero record, built without `unsafe`.
    pub const fn zeroed() -> Self {
        Self {
            ts_ns: 0,
            len: 0,
            data: [0; MODBUS_MAX_ADU],
        }
    }

    /// The valid part of `data`, or `None` if `len` is out of range.
    pub fn frame(&self) -> Option<&[u8]> {
        self.data.get(..self.len as usize)
    }
}

impl core::fmt::Debug for ModbusRecord {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ModbusRecord")
            .field("ts_ns", &self.ts_ns)
            .field("len", &self.len)
            .field("frame", &self.frame())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_matches_the_c_header() {
        let r = ModbusRecord::zeroed();
        let base = core::ptr::addr_of!(r) as usize;
        assert_eq!(core::ptr::addr_of!(r.ts_ns) as usize - base, 0);
        assert_eq!(core::ptr::addr_of!(r.len) as usize - base, 8);
        assert_eq!(core::ptr::addr_of!(r.data) as usize - base, RECORD_HEADER);
    }
}
