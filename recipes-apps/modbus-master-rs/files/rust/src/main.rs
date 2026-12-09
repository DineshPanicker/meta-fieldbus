//! modbus_master_rs: 100 Hz SCHED_DEADLINE Modbus RTU scan-cycle master (Rust).
//!
//! Three phases:
//!   setup  -- may allocate, may fail, runs once
//!   loop   -- bounded work only: no heap, no formatting, no panics expected
//!   report -- back outside the RT path

use modbus_master::frame::{make_read_holding, parse_read_holding};
use modbus_master::gpio::GpioLine;
use modbus_master::port::{ModbusPort, PortError};
use modbus_master::rt::{self, DeadlineParams, PeriodicTimer};
use modbus_master::uapi::ModbusRecord;
use std::fmt::Display;
use std::process::ExitCode;
use std::time::Duration;

const PERIOD: Duration = Duration::from_millis(10); // 100 Hz
const RUNTIME: Duration = Duration::from_millis(3); // CPU budget per period
const DEADLINE: Duration = Duration::from_millis(8); // done 8 ms after release
const REPLY_TIMEOUT: Duration = Duration::from_millis(5); // < deadline
const CYCLES: u32 = 6000; // 60 s
const SLAVE: u8 = 1;
const MARKER_OFFSET: u32 = 27; // BCM27 on gpiochip0

// Evaluated by the compiler; stored in .rodata.
const REQUEST: [u8; 8] = make_read_holding(SLAVE, 0, 4);

#[derive(Default)]
struct Stats {
    ok: u32,
    timeouts: u32,
    io_errors: u32,
    bad_replies: u32,
    max_wake_late_ns: i64,
    max_txn_ns: i64,
    sum_txn_ns: i64,
}

fn fail(what: &str, err: impl Display) -> ExitCode {
    eprintln!("{what}: {err}");
    ExitCode::FAILURE
}
fn main() -> ExitCode {
    // A panic means a broken invariant: print it, then abort at once.
    // Same effect as `panic = "abort"` (see Cargo.toml for why that
    // can't be used under Yocto).
    std::panic::set_hook(Box::new(|info| {
        eprintln!("modbus_master_rs: {info}");
        std::process::abort();
    }));

    // ---------------- setup ----------------
    if let Err(e) = rt::lock_memory() {
        return fail("mlockall", e);
    }
    let mut port = match ModbusPort::open("/dev/modbus0") {
        Ok(p) => p,
        Err(e) => return fail("open /dev/modbus0", e),
    };
    let marker = match GpioLine::request_output("/dev/gpiochip0", MARKER_OFFSET, "modbus_master_rs")
    {
        Ok(g) => g,
        Err(e) => return fail("gpio line request", e),
    };
    if let Err(e) = rt::set_deadline(DeadlineParams {
        runtime: RUNTIME,
        deadline: DEADLINE,
        period: PERIOD,
    }) {
        return fail("sched_setattr", e);
    }

    // Everything the loop touches exists before the loop starts.
    let mut st = Stats::default();
    let mut rec = ModbusRecord::zeroed();
    let mut regs = [0u16; 4];
    let mut timer = PeriodicTimer::new(PERIOD);

    // ---------------- RT loop ----------------
    for _ in 0..CYCLES {
        let boundary = timer.wait_next();
        let woke = rt::now_ns();
        marker.set(true);

        st.max_wake_late_ns = st.max_wake_late_ns.max(woke - boundary);

        match port.transact(&REQUEST, REPLY_TIMEOUT, &mut rec) {
            Err(PortError::Timeout) => st.timeouts += 1,
            Err(_) => st.io_errors += 1,
            Ok(()) => match rec.frame().map(|f| parse_read_holding::<4>(f, SLAVE)) {
                Some(Ok(r)) => {
                    regs = r;
                    let txn = rt::now_ns() - woke;
                    st.max_txn_ns = st.max_txn_ns.max(txn);
                    st.sum_txn_ns += txn;
                    st.ok += 1;
                }
                _ => st.bad_replies += 1,
            },
        }

        marker.set(false);
    }

    // ---------------- report ----------------
    let us = |ns: i64| ns as f64 / 1000.0;
    let mean_us = if st.ok > 0 {
        us(st.sum_txn_ns) / f64::from(st.ok)
    } else {
        0.0
    };
    println!(
        "done: {CYCLES} cycles | ok {} | timeouts {} | io errors {} | bad replies {} | stale drained {}",
        st.ok,
        st.timeouts,
        st.io_errors,
        st.bad_replies,
        port.stale_drained()
    );
    println!(
        "wake-up lateness max {:.1} us | transaction mean {:.1} us max {:.1} us",
        us(st.max_wake_late_ns),
        mean_us,
        us(st.max_txn_ns)
    );
    println!(
        "last registers {} {} {} {}",
        regs[0], regs[1], regs[2], regs[3]
    );
    ExitCode::SUCCESS
}
