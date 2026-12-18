//! Privileged system orchestrator. Everything that needs root happens here,
//! in response to typed requests only.

pub mod acme;
pub mod atomic;
pub mod backup;
pub mod cache;
pub mod cage;
pub mod certificates;
pub mod cleanup;
pub mod control;
pub mod cron;
pub mod crowdsec;
pub mod database;
pub mod dispatch;
pub mod dns;
pub mod egress;
pub mod files;
pub mod firewall;
pub mod host;
pub mod ipc_server;
pub mod layout;
pub mod malware;
pub mod metrics;
pub mod optimizer;
pub mod outbound;
pub mod panel_access;
pub mod php_config;
pub mod php_versions;
pub mod secrets;
pub mod server;
pub mod services;
pub mod ssh_keys;
pub mod system;
pub mod systemd;
pub mod varnish;
pub mod watchdog;
pub mod webserver;

#[cfg(test)]
mod testutil;
