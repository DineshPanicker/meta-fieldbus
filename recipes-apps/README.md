# Modbus RTU master v2 (Rust)

A 100 Hz SCHED_DEADLINE scan-cycle master for the `/dev/modbus0` serdev driver, written in Rust.
The kernel driver and the STM32 slave stay in C.

## Layout

    recipes-apps/modbus-master-rs/
        modbus-master-rs_2.0.bb       Yocto recipe (scarthgap, inherit cargo)
        modbus-master-rs-crates.inc   crate checksums for offline fetching (libc 0.2.191)
        files/rust/                   Cargo project, binary: modbus_master_rs
            src/frame.rs   CRC-16, request building, response parsing (const fn, no OS calls)
            src/uapi.rs    #[repr(C)] copy of the driver's struct modbus_record
            src/port.rs    owns /dev/modbus0, one bounded request/response transaction
            src/gpio.rs    cycle-marker output on BCM27 via the GPIO character device (uAPI v2)
            src/rt.rs      mlockall, SCHED_DEADLINE, absolute-time periodic timer
            src/main.rs    the scan loop
            tests/port.rs  integration tests against a fake driver (Unix datagram socket)

Timing: period 10 ms, runtime 3 ms, deadline 8 ms.
Minimum Rust version: 1.75, the version Yocto scarthgap ships.

## ABI with the driver

`src/uapi.rs` mirrors `struct modbus_record` from the driver's `modbus_uapi.h`:
`ts_ns` (u64) at offset 0, `len` (u32) at offset 8, `data[256]` at offset 12, 272 bytes in total.
Compile-time asserts check the size and alignment, and a unit test checks the field offsets.
If the driver's struct changes, update this file too.

## Host build and tests

    cd recipes-apps/modbus-master-rs/files/rust
    cargo build --release
    cargo test        # 6 unit tests + 3 integration tests

## Yocto

Add to `build/conf/local.conf` (the leading space matters):

    IMAGE_INSTALL:append = " modbus-master-rs"

Then build:

    bitbake modbus-master-rs
    bitbake core-image-minimal

The first build compiles Yocto's Rust toolchain and can take an hour or more.
After that, rebuilds take about a minute. BitBake fetches the libc crate itself
and checks it against `modbus-master-rs-crates.inc`.

If you add or update a crate, regenerate the checksums:

    bitbake -c update_crates modbus-master-rs

## Panics

The release profile does not set `panic = "abort"`. Yocto builds its own Rust standard
library, and its `panic_abort` crate is not built for the abort strategy, so linking fails with
"the crate `panic_abort` does not have the panic strategy `abort`".
Instead, `main()` installs a panic hook that prints the message and calls
`std::process::abort()`, so a panic still never unwinds through the RT loop.

## Before running on the Pi

The kernel driver needs three changes first:

- `read()` returns `-EAGAIN` when the device is opened with `O_NONBLOCK` and no frame is ready
- a `.poll` handler, so the master can wait on the device with a timeout
- each record is zeroed before `copy_to_user()`, so padding bytes don't leak kernel memory

Run only one master at a time. The C, C++ and Rust masters all open `/dev/modbus0`
and request GPIO BCM27, so a second one fails to start.
