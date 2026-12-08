//! Tests `ModbusPort::transact()` without hardware.
//!
//! A `UnixDatagram` pair stands in for `/dev/modbus0`: like the driver it keeps
//! message boundaries (one read = one record), supports poll, and returns
//! EAGAIN when empty in non-blocking mode. A thread plays the driver.
//!
//! The fake driver builds each record byte by byte from the C layout, so this
//! also cross-checks `#[repr(C)] ModbusRecord` from the other side.

use modbus_master::frame::{make_read_holding, parse_read_holding, BENCH_REPLY};
use modbus_master::port::{ModbusPort, PortError};
use modbus_master::uapi::ModbusRecord;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixDatagram;
use std::thread;
use std::time::{Duration, Instant};

const REQUEST: [u8; 8] = make_read_holding(1, 0, 4);

fn record_bytes(tag: u64, frame: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(272);
    b.extend_from_slice(&tag.to_ne_bytes()); // offset 0: ts_ns
    b.extend_from_slice(&(frame.len() as u32).to_ne_bytes()); // offset 8: len
    b.extend_from_slice(frame); // offset 12: data
    b.resize(272, 0); // rest of data[] + 4 bytes tail padding
    b
}

fn setup() -> (ModbusPort, UnixDatagram) {
    let (master, driver) = UnixDatagram::pair().unwrap();
    master.set_nonblocking(true).unwrap(); // as ModbusPort::open() would
    (ModbusPort::adopt(OwnedFd::from(master)), driver)
}

fn fake_driver(sock: UnixDatagram, delay: Duration, tag: u64) -> thread::JoinHandle<UnixDatagram> {
    thread::spawn(move || {
        let mut req = [0u8; 16];
        let n = sock.recv(&mut req).unwrap();
        assert_eq!(&req[..n], &REQUEST);
        thread::sleep(delay);
        sock.send(&record_bytes(tag, &BENCH_REPLY)).unwrap();
        sock
    })
}

#[test]
fn normal_reply() {
    let (mut port, drv) = setup();
    let h = fake_driver(drv, Duration::from_millis(1), 1);
    let mut rec = ModbusRecord::zeroed();
    assert_eq!(
        port.transact(&REQUEST, Duration::from_millis(50), &mut rec),
        Ok(())
    );
    h.join().unwrap();
    assert_eq!(rec.ts_ns, 1);
    assert_eq!(
        parse_read_holding::<4>(rec.frame().unwrap(), 1),
        Ok([100, 200, 300, 400])
    );
}

#[test]
fn timeout_then_stale_drain() {
    let (mut port, drv) = setup();
    let mut rec = ModbusRecord::zeroed();

    // Cycle 1: reply arrives 30 ms late, we give up after 5 ms.
    let h = fake_driver(drv, Duration::from_millis(30), 111);
    let t0 = Instant::now();
    assert_eq!(
        port.transact(&REQUEST, Duration::from_millis(5), &mut rec),
        Err(PortError::Timeout)
    );
    assert!(
        t0.elapsed() < Duration::from_millis(20),
        "wait was not bounded"
    );
    let drv = h.join().unwrap(); // the late reply (tag 111) is now queued

    // Cycle 2: must discard tag 111 and return the fresh reply (tag 222).
    let h = fake_driver(drv, Duration::from_millis(1), 222);
    assert_eq!(
        port.transact(&REQUEST, Duration::from_millis(50), &mut rec),
        Ok(())
    );
    h.join().unwrap();
    assert_eq!(rec.ts_ns, 222);
    assert_eq!(port.stale_drained(), 1);
}

#[test]
fn short_record_rejected() {
    let (mut port, drv) = setup();
    let h = thread::spawn(move || {
        let mut req = [0u8; 16];
        drv.recv(&mut req).unwrap();
        drv.send(&[0u8; 6]).unwrap(); // shorter than the record header
    });
    let mut rec = ModbusRecord::zeroed();
    assert_eq!(
        port.transact(&REQUEST, Duration::from_millis(50), &mut rec),
        Err(PortError::ShortRecord)
    );
    h.join().unwrap();
}
