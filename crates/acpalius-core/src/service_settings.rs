//! The basic settings of MariaDB and OpenResty that the Admin Area edits.
//! They are typed numbers and switches with fixed ranges: no config text
//! travels to the daemon, which writes the files itself.

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use crate::tweaks::{Service, Tweaks, Value};
use crate::validation::ValidationError;

/// `state.db` setting that keeps what was last applied.
pub const MARIADB_SETTING: &str = "mariadb_settings";
pub const OPENRESTY_SETTING: &str = "openresty_settings";
pub const POSTGRESQL_SETTING: &str = "postgresql_settings";
pub const REDIS_SETTING: &str = "redis_settings";

fn within(field: &'static str, value: u32, min: u32, max: u32) -> Result<u32, ValidationError> {
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(ValidationError::OutOfRange { field, min, max })
    }
}

fn within_optional(
    field: &'static str,
    value: Option<u32>,
    min: u32,
    max: u32,
) -> Result<Option<u32>, ValidationError> {
    value
        .map(|value| within(field, value, min, max))
        .transpose()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMariadb {
    max_connections: Option<u32>,
    innodb_buffer_pool_mb: Option<u32>,
    max_allowed_packet_mb: Option<u32>,
    slow_query_log: bool,
    long_query_time_s: u32,
    #[serde(default)]
    tweaks: BTreeMap<String, Value>,
}

/// What the administrator may change in MariaDB. An empty number keeps the
/// value of the performance profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawMariadb")]
pub struct MariadbSettings {
    max_connections: Option<u32>,
    innodb_buffer_pool_mb: Option<u32>,
    max_allowed_packet_mb: Option<u32>,
    slow_query_log: bool,
    long_query_time_s: u32,
    tweaks: Tweaks,
}

impl Default for MariadbSettings {
    fn default() -> Self {
        Self {
            max_connections: None,
            innodb_buffer_pool_mb: None,
            max_allowed_packet_mb: None,
            slow_query_log: false,
            long_query_time_s: 2,
            tweaks: Tweaks::default(),
        }
    }
}

impl MariadbSettings {
    pub const CONNECTIONS: (u32, u32) = (10, 5000);
    pub const BUFFER_POOL_MB: (u32, u32) = (64, 1_048_576);
    pub const PACKET_MB: (u32, u32) = (1, 1024);
    pub const LONG_QUERY_S: (u32, u32) = (1, 60);

    pub fn new(
        max_connections: Option<u32>,
        innodb_buffer_pool_mb: Option<u32>,
        max_allowed_packet_mb: Option<u32>,
        slow_query_log: bool,
        long_query_time_s: u32,
    ) -> Result<Self, ValidationError> {
        Ok(Self {
            max_connections: within_optional(
                "max_connections",
                max_connections,
                Self::CONNECTIONS.0,
                Self::CONNECTIONS.1,
            )?,
            innodb_buffer_pool_mb: within_optional(
                "innodb_buffer_pool_size",
                innodb_buffer_pool_mb,
                Self::BUFFER_POOL_MB.0,
                Self::BUFFER_POOL_MB.1,
            )?,
            max_allowed_packet_mb: within_optional(
                "max_allowed_packet",
                max_allowed_packet_mb,
                Self::PACKET_MB.0,
                Self::PACKET_MB.1,
            )?,
            slow_query_log,
            long_query_time_s: within(
                "long_query_time",
                long_query_time_s,
                Self::LONG_QUERY_S.0,
                Self::LONG_QUERY_S.1,
            )?,
            tweaks: Tweaks::default(),
        })
    }

    /// The fine settings; they are checked against MariaDB's table.
    #[must_use]
    pub fn with_tweaks(mut self, tweaks: Tweaks) -> Self {
        self.tweaks = tweaks;
        self
    }

    pub fn tweaks(&self) -> &Tweaks {
        &self.tweaks
    }

    pub fn max_connections(&self) -> Option<u32> {
        self.max_connections
    }

    pub fn innodb_buffer_pool_mb(&self) -> Option<u32> {
        self.innodb_buffer_pool_mb
    }

    pub fn max_allowed_packet_mb(&self) -> Option<u32> {
        self.max_allowed_packet_mb
    }

    pub fn slow_query_log(&self) -> bool {
        self.slow_query_log
    }

    pub fn long_query_time_s(&self) -> u32 {
        self.long_query_time_s
    }
}

impl TryFrom<RawMariadb> for MariadbSettings {
    type Error = ValidationError;

    fn try_from(raw: RawMariadb) -> Result<Self, ValidationError> {
        Ok(Self::new(
            raw.max_connections,
            raw.innodb_buffer_pool_mb,
            raw.max_allowed_packet_mb,
            raw.slow_query_log,
            raw.long_query_time_s,
        )?
        .with_tweaks(Tweaks::new(Service::Mariadb, raw.tweaks)?))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawPostgresql {
    max_connections: Option<u32>,
    shared_buffers_mb: Option<u32>,
    work_mem_mb: Option<u32>,
    log_min_duration_ms: Option<u32>,
    #[serde(default)]
    tweaks: BTreeMap<String, Value>,
}

/// What the administrator may change in PostgreSQL, for every installed
/// cluster. An empty number keeps the value of the performance profile; no
/// duration means slow statements are not logged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawPostgresql")]
pub struct PostgresqlSettings {
    max_connections: Option<u32>,
    shared_buffers_mb: Option<u32>,
    work_mem_mb: Option<u32>,
    log_min_duration_ms: Option<u32>,
    tweaks: Tweaks,
}

impl PostgresqlSettings {
    pub const CONNECTIONS: (u32, u32) = (10, 5000);
    pub const SHARED_BUFFERS_MB: (u32, u32) = (16, 1_048_576);
    pub const WORK_MEM_MB: (u32, u32) = (1, 4096);
    pub const SLOW_STATEMENT_MS: (u32, u32) = (100, 600_000);

    pub fn new(
        max_connections: Option<u32>,
        shared_buffers_mb: Option<u32>,
        work_mem_mb: Option<u32>,
        log_min_duration_ms: Option<u32>,
    ) -> Result<Self, ValidationError> {
        Ok(Self {
            max_connections: within_optional(
                "max_connections",
                max_connections,
                Self::CONNECTIONS.0,
                Self::CONNECTIONS.1,
            )?,
            shared_buffers_mb: within_optional(
                "shared_buffers",
                shared_buffers_mb,
                Self::SHARED_BUFFERS_MB.0,
                Self::SHARED_BUFFERS_MB.1,
            )?,
            work_mem_mb: within_optional(
                "work_mem",
                work_mem_mb,
                Self::WORK_MEM_MB.0,
                Self::WORK_MEM_MB.1,
            )?,
            log_min_duration_ms: within_optional(
                "log_min_duration_statement",
                log_min_duration_ms,
                Self::SLOW_STATEMENT_MS.0,
                Self::SLOW_STATEMENT_MS.1,
            )?,
            tweaks: Tweaks::default(),
        })
    }

    /// The fine settings; they are checked against PostgreSQL's table.
    #[must_use]
    pub fn with_tweaks(mut self, tweaks: Tweaks) -> Self {
        self.tweaks = tweaks;
        self
    }

    pub fn tweaks(&self) -> &Tweaks {
        &self.tweaks
    }

    pub fn max_connections(&self) -> Option<u32> {
        self.max_connections
    }

    pub fn shared_buffers_mb(&self) -> Option<u32> {
        self.shared_buffers_mb
    }

    pub fn work_mem_mb(&self) -> Option<u32> {
        self.work_mem_mb
    }

    pub fn log_min_duration_ms(&self) -> Option<u32> {
        self.log_min_duration_ms
    }
}

impl TryFrom<RawPostgresql> for PostgresqlSettings {
    type Error = ValidationError;

    fn try_from(raw: RawPostgresql) -> Result<Self, ValidationError> {
        Ok(Self::new(
            raw.max_connections,
            raw.shared_buffers_mb,
            raw.work_mem_mb,
            raw.log_min_duration_ms,
        )?
        .with_tweaks(Tweaks::new(Service::Postgresql, raw.tweaks)?))
    }
}

/// What a site's Redis does when it is full. Only these exist: the word goes
/// into the config file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RedisPolicy {
    /// Evicts only keys that expire, so queued jobs are kept.
    #[default]
    VolatileLru,
    VolatileLfu,
    VolatileTtl,
    AllkeysLru,
    AllkeysLfu,
    /// Refuses writes when full.
    Noeviction,
}

impl RedisPolicy {
    pub const ALL: [Self; 6] = [
        Self::VolatileLru,
        Self::VolatileLfu,
        Self::VolatileTtl,
        Self::AllkeysLru,
        Self::AllkeysLfu,
        Self::Noeviction,
    ];

    /// The name Redis knows it by.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::VolatileLru => "volatile-lru",
            Self::VolatileLfu => "volatile-lfu",
            Self::VolatileTtl => "volatile-ttl",
            Self::AllkeysLru => "allkeys-lru",
            Self::AllkeysLfu => "allkeys-lfu",
            Self::Noeviction => "noeviction",
        }
    }

    pub fn parse(input: &str) -> Result<Self, ValidationError> {
        Self::ALL
            .into_iter()
            .find(|policy| policy.as_str() == input)
            .ok_or(ValidationError::Unsupported("Redis eviction policy"))
    }

    /// Whether keys without an expiry can be evicted, such as queued jobs.
    pub fn evicts_everything(self) -> bool {
        matches!(self, Self::AllkeysLru | Self::AllkeysLfu)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRedis {
    policy: RedisPolicy,
    idle_timeout_s: u32,
    max_clients: Option<u32>,
    #[serde(default)]
    tweaks: BTreeMap<String, Value>,
}

/// Applies to the Redis of every site that has one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawRedis")]
pub struct RedisSettings {
    policy: RedisPolicy,
    idle_timeout_s: u32,
    max_clients: Option<u32>,
    tweaks: Tweaks,
}

impl RedisSettings {
    /// 0 never closes an idle client.
    pub const IDLE_TIMEOUT_S: (u32, u32) = (0, 86_400);
    pub const MAX_CLIENTS: (u32, u32) = (10, 10_000);

    pub fn new(
        policy: RedisPolicy,
        idle_timeout_s: u32,
        max_clients: Option<u32>,
    ) -> Result<Self, ValidationError> {
        Ok(Self {
            policy,
            idle_timeout_s: within(
                "timeout",
                idle_timeout_s,
                Self::IDLE_TIMEOUT_S.0,
                Self::IDLE_TIMEOUT_S.1,
            )?,
            max_clients: within_optional(
                "maxclients",
                max_clients,
                Self::MAX_CLIENTS.0,
                Self::MAX_CLIENTS.1,
            )?,
            tweaks: Tweaks::default(),
        })
    }

    /// The fine settings; they are checked against Redis' table.
    #[must_use]
    pub fn with_tweaks(mut self, tweaks: Tweaks) -> Self {
        self.tweaks = tweaks;
        self
    }

    pub fn tweaks(&self) -> &Tweaks {
        &self.tweaks
    }

    pub fn policy(&self) -> RedisPolicy {
        self.policy
    }

    pub fn idle_timeout_s(&self) -> u32 {
        self.idle_timeout_s
    }

    pub fn max_clients(&self) -> Option<u32> {
        self.max_clients
    }
}

impl TryFrom<RawRedis> for RedisSettings {
    type Error = ValidationError;

    fn try_from(raw: RawRedis) -> Result<Self, ValidationError> {
        Ok(Self::new(raw.policy, raw.idle_timeout_s, raw.max_clients)?
            .with_tweaks(Tweaks::new(Service::Redis, raw.tweaks)?))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOpenresty {
    client_max_body_mb: u32,
    gzip: bool,
    keepalive_timeout_s: u32,
    worker_connections: u32,
    #[serde(default)]
    tweaks: BTreeMap<String, Value>,
}

/// The `http` and `events` basics of the main OpenResty configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RawOpenresty")]
pub struct OpenrestySettings {
    client_max_body_mb: u32,
    gzip: bool,
    keepalive_timeout_s: u32,
    worker_connections: u32,
    tweaks: Tweaks,
}

impl Default for OpenrestySettings {
    fn default() -> Self {
        Self {
            client_max_body_mb: 64,
            gzip: false,
            keepalive_timeout_s: 65,
            worker_connections: 1024,
            tweaks: Tweaks::default(),
        }
    }
}

impl OpenrestySettings {
    pub const BODY_MB: (u32, u32) = (1, 4096);
    pub const KEEPALIVE_S: (u32, u32) = (0, 600);
    pub const WORKER_CONNECTIONS: (u32, u32) = (128, 16_384);

    pub fn new(
        client_max_body_mb: u32,
        gzip: bool,
        keepalive_timeout_s: u32,
        worker_connections: u32,
    ) -> Result<Self, ValidationError> {
        Ok(Self {
            client_max_body_mb: within(
                "client_max_body_size",
                client_max_body_mb,
                Self::BODY_MB.0,
                Self::BODY_MB.1,
            )?,
            gzip,
            keepalive_timeout_s: within(
                "keepalive_timeout",
                keepalive_timeout_s,
                Self::KEEPALIVE_S.0,
                Self::KEEPALIVE_S.1,
            )?,
            worker_connections: within(
                "worker_connections",
                worker_connections,
                Self::WORKER_CONNECTIONS.0,
                Self::WORKER_CONNECTIONS.1,
            )?,
            tweaks: Tweaks::default(),
        })
    }

    /// The fine settings; they are checked against OpenResty's table.
    #[must_use]
    pub fn with_tweaks(mut self, tweaks: Tweaks) -> Self {
        self.tweaks = tweaks;
        self
    }

    pub fn tweaks(&self) -> &Tweaks {
        &self.tweaks
    }

    pub fn client_max_body_mb(&self) -> u32 {
        self.client_max_body_mb
    }

    pub fn gzip(&self) -> bool {
        self.gzip
    }

    pub fn keepalive_timeout_s(&self) -> u32 {
        self.keepalive_timeout_s
    }

    pub fn worker_connections(&self) -> u32 {
        self.worker_connections
    }
}

impl TryFrom<RawOpenresty> for OpenrestySettings {
    type Error = ValidationError;

    fn try_from(raw: RawOpenresty) -> Result<Self, ValidationError> {
        Ok(Self::new(
            raw.client_max_body_mb,
            raw.gzip,
            raw.keepalive_timeout_s,
            raw.worker_connections,
        )?
        .with_tweaks(Tweaks::new(Service::Openresty, raw.tweaks)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mariadb_numbers_outside_their_range_are_refused() {
        assert!(MariadbSettings::new(Some(9), None, None, false, 2).is_err());
        assert!(MariadbSettings::new(Some(5001), None, None, false, 2).is_err());
        assert!(MariadbSettings::new(None, Some(63), None, false, 2).is_err());
        assert!(MariadbSettings::new(None, None, Some(0), false, 2).is_err());
        assert!(MariadbSettings::new(None, None, Some(1025), false, 2).is_err());
        assert!(MariadbSettings::new(None, None, None, true, 0).is_err());
        assert!(MariadbSettings::new(None, None, None, true, 61).is_err());
        assert!(MariadbSettings::new(Some(200), Some(512), Some(64), true, 5).is_ok());
    }

    #[test]
    fn a_mariadb_value_from_the_socket_is_checked_again() {
        let bad = r#"{"max_connections":1,"innodb_buffer_pool_mb":null,"max_allowed_packet_mb":null,"slow_query_log":false,"long_query_time_s":2}"#;
        assert!(serde_json::from_str::<MariadbSettings>(bad).is_err());
        let extra = r#"{"max_connections":null,"innodb_buffer_pool_mb":null,"max_allowed_packet_mb":null,"slow_query_log":false,"long_query_time_s":2,"init_file":"/x"}"#;
        assert!(serde_json::from_str::<MariadbSettings>(extra).is_err());
        let settings = MariadbSettings::new(Some(300), None, Some(32), true, 3).unwrap();
        let text = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            serde_json::from_str::<MariadbSettings>(&text).unwrap(),
            settings
        );
    }

    #[test]
    fn postgresql_numbers_outside_their_range_are_refused() {
        assert!(PostgresqlSettings::new(Some(9), None, None, None).is_err());
        assert!(PostgresqlSettings::new(Some(5001), None, None, None).is_err());
        assert!(PostgresqlSettings::new(None, Some(15), None, None).is_err());
        assert!(PostgresqlSettings::new(None, None, Some(0), None).is_err());
        assert!(PostgresqlSettings::new(None, None, Some(4097), None).is_err());
        assert!(PostgresqlSettings::new(None, None, None, Some(99)).is_err());
        assert!(PostgresqlSettings::new(None, None, None, Some(600_001)).is_err());
        assert!(PostgresqlSettings::new(Some(200), Some(512), Some(8), Some(500)).is_ok());
    }

    #[test]
    fn a_postgresql_value_from_the_socket_is_checked_again() {
        let bad = r#"{"max_connections":1,"shared_buffers_mb":null,"work_mem_mb":null,"log_min_duration_ms":null}"#;
        assert!(serde_json::from_str::<PostgresqlSettings>(bad).is_err());
        let extra = r#"{"max_connections":null,"shared_buffers_mb":null,"work_mem_mb":null,"log_min_duration_ms":null,"archive_command":"x"}"#;
        assert!(serde_json::from_str::<PostgresqlSettings>(extra).is_err());
        let settings = PostgresqlSettings::new(Some(300), None, Some(16), Some(250)).unwrap();
        let text = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            serde_json::from_str::<PostgresqlSettings>(&text).unwrap(),
            settings
        );
        assert_eq!(PostgresqlSettings::default().log_min_duration_ms(), None);
    }

    #[test]
    fn only_the_listed_redis_policies_exist() {
        for policy in RedisPolicy::ALL {
            assert_eq!(RedisPolicy::parse(policy.as_str()).unwrap(), policy);
        }
        assert!(RedisPolicy::parse("allkeys-random").is_err());
        assert!(RedisPolicy::parse("noeviction\nmodule-load /x").is_err());
        assert!(serde_json::from_str::<RedisPolicy>("\"allkeys-random\"").is_err());
        assert_eq!(RedisPolicy::default().as_str(), "volatile-lru");
        assert!(RedisPolicy::AllkeysLru.evicts_everything());
        assert!(!RedisPolicy::VolatileLru.evicts_everything());
    }

    #[test]
    fn redis_numbers_outside_their_range_are_refused() {
        let policy = RedisPolicy::default();
        assert!(RedisSettings::new(policy, 86_401, None).is_err());
        assert!(RedisSettings::new(policy, 0, Some(9)).is_err());
        assert!(RedisSettings::new(policy, 0, Some(10_001)).is_err());
        assert!(RedisSettings::new(RedisPolicy::Noeviction, 300, Some(500)).is_ok());
        let bad = r#"{"policy":"volatile_lru","idle_timeout_s":0,"max_clients":1}"#;
        assert!(serde_json::from_str::<RedisSettings>(bad).is_err());
        let extra =
            r#"{"policy":"volatile_lru","idle_timeout_s":0,"max_clients":null,"save":"1 1"}"#;
        assert!(serde_json::from_str::<RedisSettings>(extra).is_err());
        let settings = RedisSettings::new(RedisPolicy::AllkeysLfu, 60, Some(100)).unwrap();
        let text = serde_json::to_string(&settings).unwrap();
        assert_eq!(
            serde_json::from_str::<RedisSettings>(&text).unwrap(),
            settings
        );
    }

    #[test]
    fn openresty_numbers_outside_their_range_are_refused() {
        assert!(OpenrestySettings::new(0, false, 65, 1024).is_err());
        assert!(OpenrestySettings::new(4097, false, 65, 1024).is_err());
        assert!(OpenrestySettings::new(64, false, 601, 1024).is_err());
        assert!(OpenrestySettings::new(64, false, 65, 127).is_err());
        assert!(OpenrestySettings::new(64, false, 65, 16_385).is_err());
        assert!(OpenrestySettings::new(64, true, 0, 128).is_ok());
    }

    #[test]
    fn an_openresty_value_from_the_socket_is_checked_again() {
        let bad = r#"{"client_max_body_mb":0,"gzip":false,"keepalive_timeout_s":65,"worker_connections":1024}"#;
        assert!(serde_json::from_str::<OpenrestySettings>(bad).is_err());
        let extra = r#"{"client_max_body_mb":64,"gzip":false,"keepalive_timeout_s":65,"worker_connections":1024,"lua":"x"}"#;
        assert!(serde_json::from_str::<OpenrestySettings>(extra).is_err());
    }

    #[test]
    fn the_defaults_are_inside_their_ranges() {
        let mariadb = MariadbSettings::default();
        assert!(
            MariadbSettings::new(
                mariadb.max_connections(),
                mariadb.innodb_buffer_pool_mb(),
                mariadb.max_allowed_packet_mb(),
                mariadb.slow_query_log(),
                mariadb.long_query_time_s()
            )
            .is_ok()
        );
        let openresty = OpenrestySettings::default();
        assert!(
            OpenrestySettings::new(
                openresty.client_max_body_mb(),
                openresty.gzip(),
                openresty.keepalive_timeout_s(),
                openresty.worker_connections()
            )
            .is_ok()
        );
    }
}
