//! The parts of UKMM that both frontends share.
//!
//! The library exists so that the `ukmm` binary and the `ukmm-legacy`
//! binary can share the startup path ([`startup`]) without duplicating it.

mod ipc;
pub mod startup;
