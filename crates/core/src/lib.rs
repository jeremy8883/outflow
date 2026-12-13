//! Outflow core: all application logic, independent of any UI/transport layer.
//!
//! The Axum web server and the CLI each provide a thin adapter that obtains a
//! `Connection` (behind a `Mutex`), then calls the `*_impl` functions here.
//! Progress for the long-running AI commands is reported through a
//! caller-supplied `emit` closure, so this crate isn't coupled to any transport.

pub mod commands;
pub(crate) mod dates;
pub mod db;
pub mod error;
pub mod models;
pub mod rules_tree;
