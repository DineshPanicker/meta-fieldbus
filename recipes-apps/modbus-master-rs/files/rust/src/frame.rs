//! Modbus RTU frame encoding and decoding.
//!
//! Everything here is a `const fn`, so the bench vectors below are checked by
//! the compiler: a wrong CRC is a build error, not a bus error.

use core::fmt;

/// CRC-16/MODBUS: init 0xFFFF, reflected polynomial 0xA001, no final XOR.
///
/// `for` loops are not allowed in a `const fn` on stable Rust, hence `while`.
pub const fn crc16(bytes: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    let mut i = 0;
    while i < bytes.len() {
        crc ^= bytes[i] as u16;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xA001
            } else {
                crc >> 1
            };
            bit += 1;
        }
        i += 1;
    }
    crc
}

// Bench vector: 01 03 00 00 00 04 carries CRC bytes 44 09 (value 0x0944, low byte first).
const _: () = assert!(crc16(&[0x01, 0x03, 0x00, 0x00, 0x00, 0x04]) == 0x0944);

/// Function codes this master uses.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionCode {
    /// 0x03, read holding registers.
    ReadHoldingRegisters = 0x03,
}

/// A slave reports an error by setting the top bit of the function code.
pub const EXCEPTION_BIT: u8 = 0x80;

/// A complete 8-byte "read holding registers" request, CRC included.
/// Address and count are big-endian on the wire; the CRC is little-endian.
///
/// `as u8` truncates on purpose and says so in the source; Rust never narrows
/// an integer silently (the C++ build needs `-Wconversion` for the same guarantee).
pub const fn make_read_holding(slave: u8, first: u16, count: u16) -> [u8; 8] {
    let mut f = [
        slave,
        FunctionCode::ReadHoldingRegisters as u8,
        (first >> 8) as u8,
        first as u8,
        (count >> 8) as u8,
        count as u8,
        0,
        0,
    ];
    let crc = crc16(f.split_at(6).0);
    f[6] = crc as u8;
    f[7] = (crc >> 8) as u8;
    f
}

/// Slice equality usable in `const` context (`==` on slices is not `const`).
#[allow(dead_code)] // only called by the compile-time asserts below
const fn bytes_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

const _: () = assert!(bytes_eq(
    &make_read_holding(1, 0, 4),
    &[0x01, 0x03, 0x00, 0x00, 0x00, 0x04, 0x44, 0x09]
));

/// Why a response was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    /// Fewer than 5 bytes: cannot even hold an exception reply.
    TooShort,
    /// Trailing CRC does not match the body.
    BadCrc,
    /// Answered by a different slave address.
    WrongSlave,
    /// Slave answered 0x83 plus an exception code.
    ExceptionReply,
    /// Some other function code.
    WrongFunction,
    /// Byte count or length does not match N registers.
    BadCount,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::TooShort => "frame too short",
            Self::BadCrc => "CRC mismatch",
            Self::WrongSlave => "reply from wrong slave",
            Self::ExceptionReply => "slave returned an exception",
            Self::WrongFunction => "unexpected function code",
            Self::BadCount => "register count mismatch",
        };
        f.write_str(s)
    }
}

/// Decode a 0x03 response carrying exactly `N` registers.
///
/// Returns the registers by value: `[u16; N]` lives on the stack, so nothing
/// is allocated. The driver already checked the CRC; it is checked again so
/// this function is correct on its own and testable with raw bytes.
pub const fn parse_read_holding<const N: usize>(
    frame: &[u8],
    slave: u8,
) -> Result<[u16; N], ParseError> {
    let len = frame.len();
    if len < 5 {
        return Err(ParseError::TooShort);
    }
    let wire_crc = frame[len - 2] as u16 | (frame[len - 1] as u16) << 8;
    if crc16(frame.split_at(len - 2).0) != wire_crc {
        return Err(ParseError::BadCrc);
    }
    if frame[0] != slave {
        return Err(ParseError::WrongSlave);
    }
    let fc = FunctionCode::ReadHoldingRegisters as u8;
    if frame[1] == EXCEPTION_BIT | fc {
        return Err(ParseError::ExceptionReply);
    }
    if frame[1] != fc {
        return Err(ParseError::WrongFunction);
    }
    if frame[2] as usize != 2 * N || len != 3 + 2 * N + 2 {
        return Err(ParseError::BadCount);
    }
    let mut regs = [0u16; N];
    let mut i = 0;
    while i < N {
        regs[i] = (frame[3 + 2 * i] as u16) << 8 | frame[4 + 2 * i] as u16;
        i += 1;
    }
    Ok(regs)
}

/// The reply captured on the bench, used by the compile-time check below.
pub const BENCH_REPLY: [u8; 13] = [
    0x01, 0x03, 0x08, 0x00, 0x64, 0x00, 0xC8, 0x01, 0x2C, 0x01, 0x90, 0x90, 0x08,
];
#[allow(dead_code)] // only called by the compile-time assert below
const fn bench_reply_decodes() -> bool {
    match parse_read_holding::<4>(&BENCH_REPLY, 1) {
        Ok(r) => r[0] == 100 && r[1] == 200 && r[2] == 300 && r[3] == 400,
        Err(_) => false,
    }
}
const _: () = assert!(bench_reply_decodes());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_reply_decodes() {
        assert_eq!(
            parse_read_holding::<4>(&BENCH_REPLY, 1),
            Ok([100, 200, 300, 400])
        );
    }

    #[test]
    fn single_bit_error_is_caught() {
        let mut f = BENCH_REPLY;
        f[4] ^= 0x01;
        assert_eq!(parse_read_holding::<4>(&f, 1), Err(ParseError::BadCrc));
    }

    #[test]
    fn wrong_slave_and_short_frames() {
        assert_eq!(
            parse_read_holding::<4>(&BENCH_REPLY, 2),
            Err(ParseError::WrongSlave)
        );
        assert_eq!(
            parse_read_holding::<4>(&BENCH_REPLY[..4], 1),
            Err(ParseError::TooShort)
        );
    }

    #[test]
    fn exception_reply() {
        let mut f = [0x01, 0x83, 0x02, 0, 0];
        let c = crc16(&f[..3]);
        f[3] = c as u8;
        f[4] = (c >> 8) as u8;
        assert_eq!(
            parse_read_holding::<4>(&f, 1),
            Err(ParseError::ExceptionReply)
        );
    }

    #[test]
    fn count_mismatch() {
        assert_eq!(
            parse_read_holding::<2>(&BENCH_REPLY, 1),
            Err(ParseError::BadCount)
        );
    }
}
