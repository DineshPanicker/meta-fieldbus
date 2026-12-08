SUMMARY = "100 Hz SCHED_DEADLINE Modbus RTU scan-cycle master (Rust)"
LICENSE = "MIT"
LIC_FILES_CHKSUM = "file://${COMMON_LICENSE_DIR}/MIT;md5=0835ade698e0bcf8506ecda2f7b4f302"

# files/rust/  Cargo.toml, Cargo.lock, src/, tests/
SRC_URI = "file://rust/"
S = "${WORKDIR}/rust"

# cargo: builds with the Yocto Rust toolchain (1.75 on scarthgap), offline.
# cargo-update-recipe-crates: `bitbake -c update_crates modbus-master-rs`
# regenerates modbus-master-rs-crates.inc from Cargo.lock.
inherit cargo cargo-update-recipe-crates

require ${BPN}-crates.inc
