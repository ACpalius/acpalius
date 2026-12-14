//! Privileged system orchestrator. Everything that needs root happens here,
//! in response to typed requests only.

pub mod atomic;
pub mod cache;
pub mod cage;
pub mod database;
pub mod dispatch;
pub mod files;
pub mod ipc_server;
pub mod layout;
pub mod server;
pub mod ssh_keys;
pub mod system;
pub mod systemd;
pub mod webserver;

#[cfg(test)]
mod testutil;
