//! The fine settings of MariaDB, PostgreSQL, Redis and OpenResty. Each service
//! has a table of the settings the panel knows: the name, the kind of value
//! and its range, and a line of help. Nothing outside the table is accepted,
//! and a value is a number in its range, a switch or one of the listed words,
//! so no config text travels to the daemon.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::validation::ValidationError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Service {
    Mariadb,
    Postgresql,
    Redis,
    Openresty,
}

impl Service {
    fn table(self) -> &'static [Field] {
        match self {
            Self::Mariadb => MARIADB,
            Self::Postgresql => POSTGRESQL,
            Self::Redis => REDIS,
            Self::Openresty => OPENRESTY,
        }
    }

    /// How a switch is written in this service's config.
    fn switch(self, on: bool) -> &'static str {
        match (self, on) {
            (Self::Mariadb, true) => "ON",
            (Self::Mariadb, false) => "OFF",
            (Self::Redis, true) => "yes",
            (Self::Redis, false) => "no",
            (_, true) => "on",
            (_, false) => "off",
        }
    }
}

/// What a kind of setting accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A whole number in `min..=max`, written with `unit` right after it.
    Int {
        min: u32,
        max: u32,
        unit: &'static str,
    },
    Bool,
    /// One of these words.
    Choice(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Connections,
    Memory,
    Storage,
    Timeouts,
    Performance,
    Logging,
    Security,
}

impl Group {
    pub const ALL: [Self; 7] = [
        Self::Connections,
        Self::Memory,
        Self::Storage,
        Self::Timeouts,
        Self::Performance,
        Self::Logging,
        Self::Security,
    ];
}

/// Where in OpenResty's main configuration a setting goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The only place of the other services.
    Anywhere,
    Main,
    Events,
    Http,
}

#[derive(Debug, Clone, Copy)]
pub struct Field {
    pub key: &'static str,
    pub group: Group,
    pub kind: Kind,
    /// What the service does without it, as text.
    pub default: &'static str,
    pub place: Place,
    pub help_en: &'static str,
    pub help_tr: &'static str,
}

const fn int(min: u32, max: u32, unit: &'static str) -> Kind {
    Kind::Int { min, max, unit }
}

const fn field(
    key: &'static str,
    group: Group,
    kind: Kind,
    default: &'static str,
    help_en: &'static str,
    help_tr: &'static str,
) -> Field {
    Field {
        key,
        group,
        kind,
        default,
        place: Place::Anywhere,
        help_en,
        help_tr,
    }
}

const fn placed(field: Field, place: Place) -> Field {
    Field { place, ..field }
}

use Group::{Connections, Logging, Memory, Performance, Security, Storage, Timeouts};

#[rustfmt::skip]
pub const MARIADB: &[Field] = &[
    field(
        "wait_timeout",
        Timeouts,
        int(1, 86_400, ""),
        "28800",
        "Seconds an idle connection is kept.",
        "Boşta bağlantının tutulduğu süre (sn).",
    ),
    field(
        "interactive_timeout",
        Timeouts,
        int(1, 86_400, ""),
        "28800",
        "Seconds an idle interactive client is kept.",
        "Boşta etkileşimli istemcinin tutulduğu süre (sn).",
    ),
    field(
        "connect_timeout",
        Timeouts,
        int(2, 3600, ""),
        "10",
        "Seconds to wait for the connection handshake.",
        "Bağlantı el sıkışması için beklenen süre (sn).",
    ),
    field(
        "innodb_lock_wait_timeout",
        Timeouts,
        int(1, 3600, ""),
        "50",
        "Seconds a transaction waits for a row lock.",
        "Bir işlemin satır kilidi için bekleme süresi (sn).",
    ),
    field(
        "max_connect_errors",
        Connections,
        int(1, 1_000_000, ""),
        "100",
        "Failed handshakes after which a host is blocked.",
        "Bir sunucunun engelleneceği başarısız bağlantı sayısı.",
    ),
    field(
        "back_log",
        Connections,
        int(1, 65_535, ""),
        "150",
        "Connections that may wait to be accepted.",
        "Kabul edilmeyi bekleyebilecek bağlantı sayısı.",
    ),
    field(
        "thread_cache_size",
        Connections,
        int(0, 16_384, ""),
        "auto",
        "Idle threads kept for new connections.",
        "Yeni bağlantılar için hazır tutulan iş parçacığı.",
    ),
    field(
        "skip_name_resolve",
        Connections,
        Kind::Bool,
        "off",
        "Do not look up host names of clients; faster, grants must use addresses.",
        "İstemci adlarını çözümleme; hızlıdır, yetkiler adresle verilmelidir.",
    ),
    field(
        "tmp_table_size",
        Memory,
        int(1, 65_536, "M"),
        "16",
        "Largest in-memory temporary table (MB).",
        "Bellekteki en büyük geçici tablo (MB).",
    ),
    field(
        "max_heap_table_size",
        Memory,
        int(1, 65_536, "M"),
        "16",
        "Largest MEMORY table (MB); also caps temporary tables.",
        "En büyük MEMORY tablosu (MB); geçici tabloları da sınırlar.",
    ),
    field(
        "sort_buffer_size",
        Memory,
        int(1, 1024, "M"),
        "2",
        "Memory of each sort (MB), per connection.",
        "Her sıralama için bellek (MB), bağlantı başına.",
    ),
    field(
        "join_buffer_size",
        Memory,
        int(1, 1024, "M"),
        "0.25",
        "Memory of each join without an index (MB), per connection.",
        "Dizinsiz birleştirme için bellek (MB), bağlantı başına.",
    ),
    field(
        "key_buffer_size",
        Memory,
        int(8, 16_384, "M"),
        "128",
        "Index cache of MyISAM tables (MB).",
        "MyISAM tablolarının dizin önbelleği (MB).",
    ),
    field(
        "table_open_cache",
        Performance,
        int(1, 1_048_576, ""),
        "2000",
        "Open table handles kept.",
        "Açık tutulan tablo tanıtıcısı sayısı.",
    ),
    field(
        "table_definition_cache",
        Performance,
        int(400, 2_097_152, ""),
        "400",
        "Table definitions kept.",
        "Önbellekte tutulan tablo tanımı sayısı.",
    ),
    field(
        "performance_schema",
        Performance,
        Kind::Bool,
        "on",
        "Detailed server statistics; off saves memory. Needs a restart.",
        "Ayrıntılı sunucu istatistikleri; kapatmak bellek kazandırır.",
    ),
    field(
        "innodb_flush_log_at_trx_commit",
        Storage,
        Kind::Choice(&["0", "1", "2"]),
        "1",
        "1 is safest; 2 flushes once a second; 0 may lose a second on a crash.",
        "1 en güvenlisi; 2 saniyede bir yazar; 0 çökmede bir saniye kaybedebilir.",
    ),
    field(
        "innodb_flush_method",
        Storage,
        Kind::Choice(&["fsync", "O_DSYNC", "O_DIRECT", "O_DIRECT_NO_FSYNC"]),
        "fsync",
        "How InnoDB writes to disk; O_DIRECT avoids double caching.",
        "InnoDB'nin diske yazma yöntemi; O_DIRECT çift önbelleği önler.",
    ),
    field(
        "innodb_file_per_table",
        Storage,
        Kind::Bool,
        "on",
        "One file per table.",
        "Her tablo için ayrı dosya.",
    ),
    field(
        "innodb_log_buffer_size",
        Storage,
        int(1, 1024, "M"),
        "16",
        "Buffer of the redo log (MB).",
        "Yineleme günlüğü arabelleği (MB).",
    ),
    field(
        "innodb_read_io_threads",
        Storage,
        int(1, 64, ""),
        "4",
        "Threads that read in the background.",
        "Arka planda okuyan iş parçacığı sayısı.",
    ),
    field(
        "innodb_write_io_threads",
        Storage,
        int(1, 64, ""),
        "4",
        "Threads that write in the background.",
        "Arka planda yazan iş parçacığı sayısı.",
    ),
    field(
        "log_queries_not_using_indexes",
        Logging,
        Kind::Bool,
        "off",
        "Also log queries that use no index; needs the slow query log.",
        "Dizin kullanmayan sorguları da kaydet; yavaş sorgu günlüğü gerekir.",
    ),
    field(
        "local_infile",
        Security,
        Kind::Bool,
        "off",
        "Allow LOAD DATA LOCAL; leave off unless an application needs it.",
        "LOAD DATA LOCAL'e izin ver; uygulama istemedikçe kapalı kalsın.",
    ),
];

#[rustfmt::skip]
pub const POSTGRESQL: &[Field] = &[
    field(
        "superuser_reserved_connections",
        Connections,
        int(0, 100, ""),
        "3",
        "Connections kept for superusers.",
        "Süper kullanıcılara ayrılan bağlantı sayısı.",
    ),
    field(
        "max_worker_processes",
        Connections,
        int(1, 256, ""),
        "8",
        "Background worker processes. Needs a restart.",
        "Arka plan işçi süreci sayısı.",
    ),
    field(
        "temp_buffers",
        Memory,
        int(1, 1024, "MB"),
        "8",
        "Memory of temporary tables per session (MB).",
        "Oturum başına geçici tablo belleği (MB).",
    ),
    field(
        "huge_pages",
        Memory,
        Kind::Choice(&["off", "try", "on"]),
        "try",
        "Use huge memory pages; on fails if the system has none.",
        "Büyük bellek sayfaları; on, sistemde yoksa açılmaz.",
    ),
    field(
        "statement_timeout",
        Timeouts,
        int(0, 86_400_000, "ms"),
        "0",
        "Cancel statements longer than this (ms); 0 is no limit.",
        "Bundan uzun sorguları iptal et (ms); 0 sınırsız.",
    ),
    field(
        "lock_timeout",
        Timeouts,
        int(0, 86_400_000, "ms"),
        "0",
        "Give up waiting for a lock after this (ms); 0 is never.",
        "Kilidi bu sürede alamazsa vazgeç (ms); 0 hiç.",
    ),
    field(
        "idle_in_transaction_session_timeout",
        Timeouts,
        int(0, 86_400_000, "ms"),
        "0",
        "End sessions idle inside a transaction after this (ms); 0 is never.",
        "İşlem içinde boşta kalan oturumu bu sürede kapat (ms); 0 hiç.",
    ),
    field(
        "tcp_keepalives_idle",
        Timeouts,
        int(0, 7200, "s"),
        "0",
        "Seconds before keepalive probes; 0 uses the system's.",
        "Canlılık sorgularından önceki süre (sn); 0 sistemin değeri.",
    ),
    field(
        "default_statistics_target",
        Performance,
        int(1, 10_000, ""),
        "100",
        "Detail of planner statistics.",
        "Planlayıcı istatistiklerinin ayrıntısı.",
    ),
    field(
        "jit",
        Performance,
        Kind::Bool,
        "on",
        "Compile heavy queries; off helps small, quick queries.",
        "Ağır sorguları derler; kapatmak küçük sorgulara yarar.",
    ),
    field(
        "max_parallel_workers_per_gather",
        Performance,
        int(0, 64, ""),
        "2",
        "Workers one query may use.",
        "Bir sorgunun kullanabileceği işçi sayısı.",
    ),
    field(
        "max_parallel_workers",
        Performance,
        int(0, 256, ""),
        "8",
        "Workers for parallel queries in all.",
        "Paralel sorgular için toplam işçi sayısı.",
    ),
    field(
        "autovacuum",
        Performance,
        Kind::Bool,
        "on",
        "Clean up dead rows automatically.",
        "Ölü satırları otomatik temizle.",
    ),
    field(
        "autovacuum_max_workers",
        Performance,
        int(1, 64, ""),
        "3",
        "Cleaning processes at once. Needs a restart.",
        "Aynı anda çalışan temizlik süreci.",
    ),
    field(
        "autovacuum_naptime",
        Performance,
        int(1, 86_400, "s"),
        "60",
        "Seconds between cleaning rounds.",
        "Temizlik turları arası süre (sn).",
    ),
    field(
        "wal_buffers",
        Storage,
        int(1, 2048, "MB"),
        "auto",
        "Memory of the write-ahead log (MB).",
        "Yazma günlüğü belleği (MB).",
    ),
    field(
        "checkpoint_timeout",
        Storage,
        int(30, 86_400, "s"),
        "300",
        "Seconds between checkpoints.",
        "Kontrol noktaları arası süre (sn).",
    ),
    field(
        "max_wal_size",
        Storage,
        int(32, 1_048_576, "MB"),
        "1024",
        "Log size that forces a checkpoint (MB).",
        "Kontrol noktası zorlayan günlük boyutu (MB).",
    ),
    field(
        "min_wal_size",
        Storage,
        int(32, 1_048_576, "MB"),
        "80",
        "Log kept for reuse (MB).",
        "Yeniden kullanım için tutulan günlük (MB).",
    ),
    field(
        "checkpoint_completion_target",
        Storage,
        Kind::Choice(&["0.5", "0.7", "0.8", "0.9"]),
        "0.9",
        "Share of the interval to spread a checkpoint over.",
        "Kontrol noktasının yayılacağı aralık oranı.",
    ),
    field(
        "synchronous_commit",
        Storage,
        Kind::Choice(&["on", "local", "off"]),
        "on",
        "off is faster but may lose the last moments on a crash.",
        "off daha hızlıdır ama çökmede son anları kaybedebilir.",
    ),
    field(
        "wal_compression",
        Storage,
        Kind::Bool,
        "off",
        "Compress full-page writes in the log.",
        "Günlükteki tam sayfa yazımlarını sıkıştır.",
    ),
    field(
        "log_connections",
        Logging,
        Kind::Bool,
        "off",
        "Log each connection.",
        "Her bağlantıyı kaydet.",
    ),
    field(
        "log_disconnections",
        Logging,
        Kind::Bool,
        "off",
        "Log the end of each session.",
        "Her oturumun bitişini kaydet.",
    ),
    field(
        "log_lock_waits",
        Logging,
        Kind::Bool,
        "off",
        "Log waits for a lock longer than a second.",
        "Bir saniyeden uzun kilit beklemelerini kaydet.",
    ),
    field(
        "log_checkpoints",
        Logging,
        Kind::Bool,
        "on",
        "Log each checkpoint.",
        "Her kontrol noktasını kaydet.",
    ),
    field(
        "password_encryption",
        Security,
        Kind::Choice(&["scram-sha-256", "md5"]),
        "scram-sha-256",
        "How new passwords are stored.",
        "Yeni parolaların saklanma biçimi.",
    ),
];

#[rustfmt::skip]
pub const REDIS: &[Field] = &[
    field(
        "tcp-keepalive",
        Timeouts,
        int(0, 3600, ""),
        "300",
        "Seconds between keepalive probes; 0 is off.",
        "Canlılık sorguları arası süre (sn); 0 kapalı.",
    ),
    field(
        "latency-monitor-threshold",
        Logging,
        int(0, 60_000, ""),
        "0",
        "Milliseconds above which latency is recorded; 0 is off.",
        "Gecikmenin kaydedileceği eşik (ms); 0 kapalı.",
    ),
    field(
        "slowlog-log-slower-than",
        Logging,
        int(0, 10_000_000, ""),
        "10000",
        "Microseconds above which a command is logged as slow.",
        "Komutun yavaş sayılacağı eşik (µs).",
    ),
    field(
        "slowlog-max-len",
        Logging,
        int(0, 10_000, ""),
        "128",
        "Slow commands remembered.",
        "Hatırlanan yavaş komut sayısı.",
    ),
    field(
        "loglevel",
        Logging,
        Kind::Choice(&["warning", "notice", "verbose", "debug"]),
        "notice",
        "How much Redis says in the journal.",
        "Redis'in günlüğe ne kadar yazacağı.",
    ),
    field(
        "databases",
        Connections,
        int(1, 256, ""),
        "16",
        "Numbered databases.",
        "Numaralı veritabanı sayısı.",
    ),
    field(
        "io-threads",
        Performance,
        int(1, 16, ""),
        "1",
        "Threads for network I/O; 1 is the plain mode.",
        "Ağ G/Ç için iş parçacığı; 1 olağan kiptir.",
    ),
    field(
        "hz",
        Performance,
        int(1, 500, ""),
        "10",
        "Background tasks per second.",
        "Saniyedeki arka plan görevi sayısı.",
    ),
    field(
        "maxmemory-samples",
        Memory,
        int(1, 64, ""),
        "5",
        "Keys sampled to choose what to evict.",
        "Neyin silineceğini seçmek için örneklenen anahtar sayısı.",
    ),
    field(
        "maxmemory-eviction-tenacity",
        Memory,
        int(0, 100, ""),
        "10",
        "Effort spent on eviction; higher frees memory faster.",
        "Silme için harcanan çaba; yükseldikçe bellek hızla boşalır.",
    ),
    field(
        "lfu-log-factor",
        Memory,
        int(0, 1000, ""),
        "10",
        "How fast the LFU counter saturates.",
        "LFU sayacının doyma hızı.",
    ),
    field(
        "lfu-decay-time",
        Memory,
        int(0, 100_000, ""),
        "1",
        "Minutes for the LFU counter to halve.",
        "LFU sayacının yarıya düşme süresi (dk).",
    ),
    field(
        "proto-max-bulk-len",
        Memory,
        int(1, 4096, "mb"),
        "512",
        "Largest single value a client may send (MB).",
        "İstemcinin gönderebileceği en büyük değer (MB).",
    ),
    field(
        "lazyfree-lazy-eviction",
        Performance,
        Kind::Bool,
        "off",
        "Free evicted values in the background.",
        "Silinen değerleri arka planda serbest bırak.",
    ),
    field(
        "lazyfree-lazy-expire",
        Performance,
        Kind::Bool,
        "off",
        "Free expired values in the background.",
        "Süresi dolan değerleri arka planda serbest bırak.",
    ),
    field(
        "lazyfree-lazy-server-del",
        Performance,
        Kind::Bool,
        "off",
        "Free replaced values in the background.",
        "Değiştirilen değerleri arka planda serbest bırak.",
    ),
    field(
        "lazyfree-lazy-user-del",
        Performance,
        Kind::Bool,
        "off",
        "Make DEL free values in the background.",
        "DEL'in değerleri arka planda serbest bırakmasını sağla.",
    ),
];

#[rustfmt::skip]
pub const OPENRESTY: &[Field] = &[
    placed(
        field(
            "worker_rlimit_nofile",
            Connections,
            int(1024, 1_048_576, ""),
            "system",
            "Open files each worker may have.",
            "Her işçinin açabileceği dosya sayısı.",
        ),
        Place::Main,
    ),
    placed(
        field(
            "worker_shutdown_timeout",
            Timeouts,
            int(1, 3600, "s"),
            "none",
            "Seconds old workers get to finish after a reload.",
            "Yeniden yüklemeden sonra eski işçilere tanınan süre (sn).",
        ),
        Place::Main,
    ),
    placed(
        field(
            "multi_accept",
            Connections,
            Kind::Bool,
            "off",
            "A worker accepts all new connections at once.",
            "İşçi bekleyen tüm yeni bağlantıları birden kabul eder.",
        ),
        Place::Events,
    ),
    placed(
        field(
            "keepalive_requests",
            Connections,
            int(1, 1_000_000, ""),
            "1000",
            "Requests served on one keep-alive connection.",
            "Bir kalıcı bağlantıda sunulan istek sayısı.",
        ),
        Place::Http,
    ),
    placed(
        field(
            "reset_timedout_connection",
            Connections,
            Kind::Bool,
            "off",
            "Reset timed-out connections to free their memory.",
            "Zaman aşımına uğrayan bağlantıyı sıfırla, belleği boşalt.",
        ),
        Place::Http,
    ),
    placed(
        field(
            "tcp_nodelay",
            Performance,
            Kind::Bool,
            "on",
            "Send small packets at once on keep-alive connections.",
            "Kalıcı bağlantılarda küçük paketleri hemen gönder.",
        ),
        Place::Http,
    ),
    placed(
        field(
            "types_hash_max_size",
            Performance,
            Kind::Choice(&["1024", "2048", "4096", "8192"]),
            "1024",
            "Size of the MIME types table.",
            "MIME türü tablosunun boyutu.",
        ),
        Place::Http,
    ),
    placed(
        field(
            "server_names_hash_bucket_size",
            Performance,
            Kind::Choice(&["32", "64", "128", "256"]),
            "64",
            "Raise for very long domain names.",
            "Çok uzun alan adlarında yükseltin.",
        ),
        Place::Http,
    ),
    placed(
        field(
            "client_header_timeout",
            Timeouts,
            int(1, 3600, "s"),
            "60",
            "Seconds to receive a request's headers.",
            "İstek başlıklarını almak için süre (sn).",
        ),
        Place::Http,
    ),
    placed(
        field(
            "client_body_timeout",
            Timeouts,
            int(1, 3600, "s"),
            "60",
            "Seconds between two reads of a request body.",
            "İstek gövdesinin iki okuması arası süre (sn).",
        ),
        Place::Http,
    ),
    placed(
        field(
            "send_timeout",
            Timeouts,
            int(1, 3600, "s"),
            "60",
            "Seconds between two writes to a client.",
            "İstemciye iki yazma arası süre (sn).",
        ),
        Place::Http,
    ),
    placed(
        field(
            "fastcgi_connect_timeout",
            Timeouts,
            int(1, 300, "s"),
            "60",
            "Seconds to connect to PHP-FPM.",
            "PHP-FPM'e bağlanmak için süre (sn).",
        ),
        Place::Http,
    ),
    placed(
        field(
            "fastcgi_send_timeout",
            Timeouts,
            int(1, 3600, "s"),
            "60",
            "Seconds between two writes to PHP-FPM.",
            "PHP-FPM'e iki yazma arası süre (sn).",
        ),
        Place::Http,
    ),
    placed(
        field(
            "client_header_buffer_size",
            Memory,
            int(1, 64, "k"),
            "1",
            "Buffer of a request's header (KB).",
            "İstek başlığı için arabellek (KB).",
        ),
        Place::Http,
    ),
    placed(
        field(
            "client_body_buffer_size",
            Memory,
            int(8, 65_536, "k"),
            "16",
            "Request bodies up to this stay in memory (KB).",
            "Bu boyuta kadar istek gövdeleri bellekte kalır (KB).",
        ),
        Place::Http,
    ),
    placed(
        field(
            "fastcgi_buffer_size",
            Memory,
            int(4, 1024, "k"),
            "8",
            "Buffer for the first part of a PHP response (KB).",
            "PHP yanıtının ilk bölümü için arabellek (KB).",
        ),
        Place::Http,
    ),
    placed(
        field(
            "log_not_found",
            Logging,
            Kind::Bool,
            "on",
            "Log requests for files that do not exist.",
            "Var olmayan dosya isteklerini kaydet.",
        ),
        Place::Http,
    ),
    placed(
        field(
            "ignore_invalid_headers",
            Security,
            Kind::Bool,
            "on",
            "Ignore headers with invalid names.",
            "Geçersiz adlı başlıkları yok say.",
        ),
        Place::Http,
    ),
    placed(
        field(
            "underscores_in_headers",
            Security,
            Kind::Bool,
            "off",
            "Accept header names with underscores.",
            "Alt çizgili başlık adlarını kabul et.",
        ),
        Place::Http,
    ),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Bool(bool),
    Int(u32),
    Word(String),
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(on) => write!(f, "{on}"),
            Self::Int(number) => write!(f, "{number}"),
            Self::Word(word) => f.write_str(word),
        }
    }
}

/// The table of a service.
pub fn fields(service: Service) -> &'static [Field] {
    service.table()
}

/// The values the administrator set; a setting that is not here is left to the
/// service. Only [`Tweaks::new`] builds one, so every key is in the service's
/// table and every value fits it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Tweaks(BTreeMap<String, Value>);

impl Tweaks {
    pub fn new(service: Service, values: BTreeMap<String, Value>) -> Result<Self, ValidationError> {
        for (key, value) in &values {
            let field = service
                .table()
                .iter()
                .find(|field| field.key == key)
                .ok_or(ValidationError::Unsupported("setting"))?;
            let fits = match (field.kind, value) {
                (Kind::Int { min, max, .. }, Value::Int(number)) => (min..=max).contains(number),
                (Kind::Bool, Value::Bool(_)) => true,
                (Kind::Choice(words), Value::Word(word)) => words.contains(&word.as_str()),
                _ => false,
            };
            if !fits {
                return Err(match field.kind {
                    Kind::Int { min, max, .. } => ValidationError::OutOfRange {
                        field: field.key,
                        min,
                        max,
                    },
                    _ => ValidationError::Unsupported("setting value"),
                });
            }
        }
        Ok(Self(values))
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn values(&self) -> &BTreeMap<String, Value> {
        &self.0
    }

    /// The config lines of the set values that belong at `place`, in the
    /// table's order, as the service writes them.
    pub fn lines(&self, service: Service, place: Place) -> Vec<String> {
        service
            .table()
            .iter()
            .filter(|field| field.place == place)
            .filter_map(|field| {
                let value = self.0.get(field.key)?;
                let text = match (field.kind, value) {
                    (Kind::Int { unit, .. }, Value::Int(number)) => format!("{number}{unit}"),
                    (Kind::Bool, Value::Bool(on)) => service.switch(*on).to_owned(),
                    (_, Value::Word(word)) => word.clone(),
                    _ => return None,
                };
                Some(match service {
                    Service::Mariadb | Service::Postgresql => format!("{} = {text}", field.key),
                    Service::Redis => format!("{} {text}", field.key),
                    Service::Openresty => format!("{} {text};", field.key),
                })
            })
            .collect()
    }
}

impl From<Tweaks> for BTreeMap<String, Value> {
    fn from(tweaks: Tweaks) -> Self {
        tweaks.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVICES: [Service; 4] = [
        Service::Mariadb,
        Service::Postgresql,
        Service::Redis,
        Service::Openresty,
    ];

    fn one(key: &str, value: Value) -> BTreeMap<String, Value> {
        BTreeMap::from([(key.to_owned(), value)])
    }

    #[test]
    fn every_table_is_consistent() {
        for service in SERVICES {
            let table = fields(service);
            assert!(table.len() >= 17, "{service:?} has {}", table.len());
            let mut keys: Vec<_> = table.iter().map(|field| field.key).collect();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(keys.len(), table.len(), "{service:?} repeats a key");
            for field in table {
                assert!(
                    field
                        .key
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b == b'_' || b == b'-'),
                    "{}",
                    field.key
                );
                assert!(!field.help_en.is_empty() && !field.help_tr.is_empty());
                match field.kind {
                    Kind::Int { min, max, unit } => {
                        assert!(min < max, "{}", field.key);
                        assert!(unit.chars().all(|c| c.is_ascii_alphabetic()));
                    }
                    Kind::Choice(words) => {
                        assert!(words.len() >= 2);
                        // Words end up in a config file: no spaces or separators.
                        assert!(words.iter().all(|word| {
                            !word.is_empty()
                                && word
                                    .bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                        }));
                    }
                    Kind::Bool => {}
                }
                // Only OpenResty has places.
                if service != Service::Openresty {
                    assert_eq!(field.place, Place::Anywhere);
                } else {
                    assert_ne!(field.place, Place::Anywhere);
                }
            }
        }
    }

    #[test]
    fn a_setting_outside_the_table_or_of_the_wrong_kind_is_refused() {
        let numbers = |key: &str, n: u32| Tweaks::new(Service::Mariadb, one(key, Value::Int(n)));
        assert!(numbers("wait_timeout", 600).is_ok());
        assert!(numbers("wait_timeout", 0).is_err());
        assert!(numbers("wait_timeout", 86_401).is_err());
        // Known to MariaDB, not to the panel: init_file loads SQL.
        assert!(numbers("init_file", 1).is_err());
        assert!(
            numbers("max_connections", 100).is_err(),
            "that one has its own field"
        );
        assert!(Tweaks::new(Service::Mariadb, one("wait_timeout", Value::Bool(true))).is_err());
        assert!(Tweaks::new(Service::Mariadb, one("local_infile", Value::Int(1))).is_err());
        // Another service's setting.
        assert!(Tweaks::new(Service::Redis, one("wait_timeout", Value::Int(5))).is_err());
    }

    #[test]
    fn a_choice_accepts_only_its_words() {
        let word = |text: &str| {
            Tweaks::new(
                Service::Mariadb,
                one("innodb_flush_method", Value::Word(text.into())),
            )
        };
        assert!(word("O_DIRECT").is_ok());
        assert!(word("o_direct").is_err());
        assert!(word("O_DIRECT\nlocal_infile = 1").is_err());
        assert!(word("").is_err());
    }

    #[test]
    fn values_are_written_the_way_each_service_reads_them() {
        let mariadb = Tweaks::new(
            Service::Mariadb,
            BTreeMap::from([
                ("tmp_table_size".into(), Value::Int(64)),
                ("skip_name_resolve".into(), Value::Bool(true)),
                ("innodb_flush_method".into(), Value::Word("O_DIRECT".into())),
            ]),
        )
        .unwrap();
        let mut lines = mariadb.lines(Service::Mariadb, Place::Anywhere);
        lines.sort();
        assert_eq!(
            lines,
            [
                "innodb_flush_method = O_DIRECT",
                "skip_name_resolve = ON",
                "tmp_table_size = 64M"
            ]
        );
        let pg = Tweaks::new(
            Service::Postgresql,
            BTreeMap::from([
                ("statement_timeout".into(), Value::Int(30_000)),
                ("jit".into(), Value::Bool(false)),
            ]),
        )
        .unwrap();
        let mut lines = pg.lines(Service::Postgresql, Place::Anywhere);
        lines.sort();
        assert_eq!(lines, ["jit = off", "statement_timeout = 30000ms"]);
        let redis = Tweaks::new(
            Service::Redis,
            BTreeMap::from([
                ("hz".into(), Value::Int(20)),
                ("lazyfree-lazy-eviction".into(), Value::Bool(true)),
            ]),
        )
        .unwrap();
        let mut lines = redis.lines(Service::Redis, Place::Anywhere);
        lines.sort();
        assert_eq!(lines, ["hz 20", "lazyfree-lazy-eviction yes"]);
    }

    #[test]
    fn openresty_lines_go_where_their_directive_is_allowed() {
        let tweaks = Tweaks::new(
            Service::Openresty,
            BTreeMap::from([
                ("worker_rlimit_nofile".into(), Value::Int(65_535)),
                ("multi_accept".into(), Value::Bool(true)),
                ("send_timeout".into(), Value::Int(30)),
                ("client_body_buffer_size".into(), Value::Int(128)),
            ]),
        )
        .unwrap();
        assert_eq!(
            tweaks.lines(Service::Openresty, Place::Main),
            ["worker_rlimit_nofile 65535;"]
        );
        assert_eq!(
            tweaks.lines(Service::Openresty, Place::Events),
            ["multi_accept on;"]
        );
        assert_eq!(
            tweaks.lines(Service::Openresty, Place::Http),
            ["send_timeout 30s;", "client_body_buffer_size 128k;"]
        );
    }

    #[test]
    fn tweaks_survive_a_round_trip_through_json() {
        let tweaks = Tweaks::new(
            Service::Redis,
            BTreeMap::from([
                ("loglevel".into(), Value::Word("warning".into())),
                ("hz".into(), Value::Int(20)),
                ("lazyfree-lazy-user-del".into(), Value::Bool(true)),
            ]),
        )
        .unwrap();
        let text = serde_json::to_string(&tweaks).unwrap();
        let back: BTreeMap<String, Value> = serde_json::from_str(&text).unwrap();
        assert_eq!(Tweaks::new(Service::Redis, back).unwrap(), tweaks);
    }
}
