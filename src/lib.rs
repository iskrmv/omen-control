//! Platform-independent fan policy. No Windows APIs here, so `cargo test`
//! exercises every safety rule on any machine.
pub mod board;
pub mod controller;
pub mod firmware;
pub mod hwmon;
pub mod policy;
pub mod release;
pub mod sensors;
