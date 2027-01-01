//! Protocol spoken over `/run/acpalius/daemon.sock`: one JSON object per line.
//!
//! Requests about a site carry its id only. The daemon reads the actual
//! settings from `state.db`, so the unprivileged side cannot hand it
//! configuration text.
//!
//! Requests about the server itself carry typed values ([`crate::admin`]) that
//! are validated again when decoded. The file manager's requests name paths
//! inside one site and are carried out as that site's user, never as root;
//! the frame is followed by `body_len` raw bytes.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::admin::{
    Banned, Channel, CrowdsecStatus, FirewallChange, FirewallStatus, Hostname, NotifyTarget,
    PanelAccess, PhpConfiguration, PhpExtension, RootPassword, Secret, ServiceAction,
    ServiceDetail, ServiceRef, Timezone,
};
use crate::files::FileAction;
use crate::metrics::{
    MetricRange, Metrics, Process, SiteMetrics, SiteStats, SiteUsage, SystemInfo,
};
use crate::models::Profile;
use crate::php::PhpIni;
use crate::service_settings::{
    MariadbSettings, OpenrestySettings, PostgresqlSettings, RedisSettings,
};
use crate::validation::DomainName;
use crate::validation::SiteId;

/// Upper bound of one frame, newline included.
pub const MAX_FRAME_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum DaemonRequest {
    /// Liveness and version check.
    Ping,
    /// Write every file the server needs again from `state.db`: server
    /// settings and the cage, vhost, certificate files, SSH keys, Redis,
    /// Varnish and cron timers of every active site. Carries no values: it is
    /// the emergency command `acpalius-cli rebuild-all`.
    RebuildAll,
    /// Render, test and activate the OpenResty vhost of a site.
    ApplyVhost {
        site_id: SiteId,
    },
    /// Serve a site over HTTPS with a certificate the person brings. Checked
    /// against the site's domain first; the key is stored sealed.
    InstallCertificate {
        site_id: SiteId,
        chain: crate::certificate::ChainPem,
        key: crate::certificate::PrivateKeyPem,
    },
    /// Take the certificate of a site away; it is served over HTTP again.
    RemoveCertificate {
        site_id: SiteId,
    },
    /// Redirect every HTTP request of a site to HTTPS, or stop doing so.
    SetForceHttps {
        site_id: SiteId,
        enabled: bool,
    },
    /// The DNS records of a site's domain in the Cloudflare account of `user_id`.
    DnsList {
        user_id: i64,
        site_id: SiteId,
    },
    /// The encryption mode of the site's zone in the caller's Cloudflare account.
    CfSslGet {
        user_id: i64,
        site_id: SiteId,
    },
    CfSslSet {
        user_id: i64,
        site_id: SiteId,
        mode: crate::cfssl::ChosenMode,
    },
    /// A new key and a certificate for the server from Cloudflare's Origin CA,
    /// installed for the site.
    IssueOriginCertificate {
        user_id: i64,
        site_id: SiteId,
        validity: crate::cfssl::OriginValidity,
    },
    /// A certificate from Let's Encrypt, ordered with the account of `user_id`
    /// and renewed by the daemon from then on.
    IssueLetsEncrypt {
        user_id: i64,
        site_id: SiteId,
        plan: crate::acme::AcmePlan,
    },
    /// How the newest Let's Encrypt order of a site is going.
    LetsEncryptProgress {
        site_id: SiteId,
    },
    /// A certificate from Let's Encrypt for the panel's own public name, ordered
    /// with the account of the administrator `user_id` and renewed by the daemon.
    IssuePanelLetsEncrypt {
        user_id: i64,
        method: crate::acme::AcmeMethod,
    },
    /// Gives the panel a public name and its Let's Encrypt certificate in one
    /// step. If the certificate cannot be had, how the panel was reached
    /// before is put back.
    SecurePanel {
        user_id: i64,
        domain: DomainName,
        method: crate::acme::AcmeMethod,
    },
    /// Use Let's Encrypt's test servers (or not). Only administrators ask.
    SetAcmeStaging {
        enabled: bool,
    },
    /// Add a record, or change `record_id`.
    DnsSave {
        user_id: i64,
        site_id: SiteId,
        record_id: Option<crate::dns::CfId>,
        record: crate::dns::DnsRecordInput,
    },
    DnsDelete {
        user_id: i64,
        site_id: SiteId,
        record_id: crate::dns::CfId,
    },
    /// Turn Cloudflare's proxy on or off for one record.
    DnsProxy {
        user_id: i64,
        site_id: SiteId,
        record_id: crate::dns::CfId,
        proxied: bool,
    },
    /// How the scheduled tasks of a site last ran and when they run next.
    /// The daemon reads this from systemd.
    CronStatus {
        site_id: SiteId,
    },
    /// Whether a PHP script of a scheduled task exists in the project folder.
    CronCheck {
        site_id: SiteId,
        script: String,
    },
    /// What one scheduled task of a site printed lately.
    CronLog {
        site_id: SiteId,
        job: i64,
    },
    /// Render, test and install the PHP-FPM pool and systemd unit of a site.
    ApplyCage {
        site_id: SiteId,
    },
    /// Install the server-wide OpenResty, SFTP and notification configuration.
    ApplyServerConfig,
    /// What the server is: system, kernel, addresses, sizes.
    SystemInfo,
    /// The sampled history of the last `range`.
    Metrics {
        range: MetricRange,
    },
    /// What one site takes right now.
    SiteUsage {
        site_id: SiteId,
    },
    /// What the kernel counted for every cage: memory, CPU, processes, disk.
    CagePressure,
    /// One site's CPU and memory over the last `range`.
    SiteMetrics {
        site_id: SiteId,
        range: MetricRange,
    },
    /// The site's disk use and database sizes; costs a little, so it is asked
    /// for on its own.
    SiteStats {
        site_id: SiteId,
        /// Measure again rather than answer from memory.
        #[serde(default)]
        fresh: bool,
    },
    /// What runs right now.
    Processes,
    /// The services the panel can control, with their state.
    Services,
    /// `systemctl` on one of them.
    ControlService {
        service: ServiceRef,
        action: ServiceAction,
    },
    /// Ask one process to end (SIGTERM). `started` must still match, so a
    /// reused pid is left alone.
    SignalProcess {
        pid: u32,
        started: u64,
    },
    /// Write and activate the database settings of a profile.
    ApplyDbProfile {
        profile: Profile,
    },
    /// Read the server-wide settings for one supported PHP version.
    PhpConfiguration {
        version: crate::models::PhpVersion,
    },
    /// Replace or reset ACpalius' PHP INI overlay; the package php.ini is untouched.
    SetPhpCustomIni {
        version: crate::models::PhpVersion,
        custom_ini: Option<PhpIni>,
    },
    /// Enable or disable an installed, supported PHP extension for FPM.
    SetPhpExtension {
        version: crate::models::PhpVersion,
        extension: PhpExtension,
        enabled: bool,
    },
    /// Write MariaDB's file again with these settings on top of the profile.
    SetMariadbSettings {
        settings: MariadbSettings,
    },
    /// Write the PostgreSQL drop-in of every cluster again with these settings.
    SetPostgresqlSettings {
        settings: PostgresqlSettings,
    },
    /// Write the config of every site's Redis again with these settings.
    SetRedisSettings {
        settings: RedisSettings,
    },
    /// Write OpenResty's main configuration again with these settings.
    SetOpenrestySettings {
        settings: OpenrestySettings,
    },
    SetHostname {
        hostname: Hostname,
    },
    SetTimezone {
        timezone: Timezone,
    },
    /// Which DNS servers the server asks. The change is tried before it is
    /// kept: when nothing answers, the old setting comes back.
    SetResolver {
        resolver: crate::resolver::Resolver,
    },
    /// Put right something the health page found.
    Fix {
        fix: crate::hostfix::HostFix,
    },
    /// The cleanup tool: how much can go, or cleaning what was chosen.
    Cleanup {
        action: crate::cleanup::CleanupAction,
    },
    FirewallStatus,
    /// Whether this is the password of the server's `root` login. Answered
    /// only while the administrator has allowed root sign-in.
    VerifyRootLogin {
        password: RootPassword,
    },
    /// Starts or stops the database manager (Adminer) on its own port.
    SetDbManager {
        enabled: bool,
        tool: crate::admin::DbTool,
    },
    /// Starts or stops the FTP server; `require_tls` refuses plain, unencrypted
    /// FTP.
    SetFtp {
        enabled: bool,
        require_tls: bool,
        limits: crate::ftp::FtpLimits,
    },
    /// Saves where backups go and when the scheduled ones may start. The secret
    /// keys of AWS S3 and Cloudflare R2 travel here and are stored encrypted;
    /// a key left out stays as it was.
    SetBackupSettings {
        settings: crate::backup::BackupSettings,
        secrets: crate::backup::BackupSecrets,
    },
    /// Tries a place for backups: makes a small repository in it and reads it back.
    TestBackupTarget {
        target: crate::backup::BackupTarget,
    },
    /// Installs WordPress on a WordPress site with WP-CLI, as the site's user.
    InstallWordpress {
        site_id: SiteId,
        install: crate::wordpress::WpInstall,
    },
    /// Installs an application on an empty PHP site, ready to use.
    InstallApp {
        site_id: SiteId,
        install: crate::apps::AppInstall,
    },
    /// A one-time sign-in to the admin of the site's WordPress.
    WordpressLogin {
        site_id: SiteId,
    },
    /// Saves the database, then brings WordPress, its plugins and themes up to date.
    WordpressUpdate {
        site_id: SiteId,
    },
    /// Makes the database manager's administrator account in an engine, or gives it
    /// a new password, and answers with it once.
    ResetDbAdmin {
        engine: crate::models::DbEngine,
    },
    /// Opens one database in the database manager without a password: the
    /// daemon makes a sign-in that reaches that database only and answers with
    /// a one-time token for the manager's sign-in page.
    OpenDbManager {
        site_id: SiteId,
        database_id: i64,
    },
    ManageFirewall {
        change: FirewallChange,
    },
    /// The firewall's presets, switches and rules. Kept when the firewall is
    /// off and loaded with it when it is turned on.
    SetFirewallPolicy {
        policy: crate::firewall_policy::FirewallPolicy,
    },
    /// Keeps the firewall change that waits to be confirmed.
    ConfirmFirewall,
    CrowdsecStatus,
    /// The panel's own update: how it stands, whether a newer release exists,
    /// or starting it.
    Update {
        action: crate::admin::UpdateAction,
    },
    /// The system packages the panel relies on: what is new, and upgrading
    /// one component.
    Packages {
        action: crate::packages::PackageAction,
    },
    /// Files brought in from another server.
    Fetch {
        action: crate::fetch::FetchAction,
    },
    /// Visits a site's pages so that they are in the cache.
    WarmCache {
        site_id: SiteId,
    },
    /// The kept logs of updates and moves.
    Runs {
        action: crate::admin::RunsAction,
    },
    /// Looking at an old server's sites and moving them in.
    ServerImport {
        action: crate::migrate::ImportAction,
    },
    /// How long bans last, the logs CrowdSec reads, its collections and the
    /// networks it never bans.
    SetCrowdsecSettings {
        settings: crate::crowdsec_policy::CrowdsecSettings,
    },
    /// The bans that cover one address or network, whatever their number.
    CrowdsecLookup {
        address: Banned,
    },
    /// Restarts the server a few seconds from now. `hard` does not stop the
    /// services first, as pressing the reset button would.
    Reboot {
        hard: bool,
    },
    /// Starts CrowdSec and keeps it on at boot, or stops it and keeps it off.
    CrowdsecPower {
        enabled: bool,
    },
    /// Somebody stopped being an administrator, or got a new password from
    /// another one: takes back what was handed to them outside the panel.
    RevokeAdmin,
    /// An administrator just signed in from here: keep it out of the bans.
    TrustAddress {
        address: std::net::IpAddr,
    },
    /// Ban an address or network by hand.
    BanAddress {
        ban: crate::crowdsec_policy::ManualBan,
    },
    /// Lift the CrowdSec ban of an address or network.
    Unban {
        address: Banned,
    },
    /// The panel's port, and its public name with a certificate.
    SetPanelAccess {
        access: PanelAccess,
    },
    /// The Cloudflare token of one panel account: verified with Cloudflare,
    /// then stored encrypted for that account only. `None` removes it.
    SetCloudflareToken {
        user_id: i64,
        token: Option<Secret>,
    },
    SetNotification {
        target: NotifyTarget,
    },
    RemoveNotification {
        channel: Channel,
    },
    TestNotification {
        channel: Channel,
    },
    /// One file manager operation, followed by `body_len` bytes.
    Files {
        site_id: SiteId,
        action: FileAction,
        body_len: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    NotFound,
    Unsupported,
    ConfigRejected,
    PhpConfigRejected,
    /// MariaDB or OpenResty did not accept the settings.
    ServiceConfigRejected,
    /// The name or port is already taken.
    Conflict,
    /// Another service did not accept what was sent to it.
    Rejected,
    /// The file manager will not or may not do that.
    Refused,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum DaemonResponse {
    Pong {
        version: String,
    },
    Applied {
        site_id: SiteId,
    },
    ServerConfigured,
    /// What `RebuildAll` did, site by site.
    Rebuilt {
        report: RebuildReport,
    },
    /// A restart or profile change succeeded.
    Done,
    SystemInfo {
        info: SystemInfo,
    },
    Metrics {
        metrics: Metrics,
    },
    Processes {
        processes: Vec<Process>,
    },
    /// Empty until two samples have been taken.
    SiteUsage {
        usage: Option<SiteUsage>,
    },
    CagePressure {
        cages: Vec<(SiteId, crate::isolation::CagePressure)>,
    },
    SiteMetrics {
        metrics: SiteMetrics,
    },
    SiteStats {
        stats: SiteStats,
    },
    Services {
        services: Vec<ServiceDetail>,
    },
    PhpConfiguration {
        configuration: PhpConfiguration,
    },
    Firewall {
        status: FirewallStatus,
    },
    /// The administrator account of the database manager, shown once.
    DbAdminLogin {
        user: String,
        password: crate::admin::Credential,
    },
    /// The token of a one-time sign-in to the database manager.
    DbManagerLogin {
        token: String,
    },
    RootLogin {
        valid: bool,
    },
    Crowdsec {
        status: CrowdsecStatus,
    },
    /// The one-use file that signs in, in the site's web root.
    WordpressLogin {
        file: String,
    },
    Update {
        info: crate::admin::UpdateInfo,
    },
    Packages {
        report: crate::packages::PackageReport,
    },
    Cleanup {
        report: crate::cleanup::CleanupReport,
    },
    Dns {
        view: crate::dns::DnsView,
    },
    CfSsl {
        state: crate::cfssl::CfSslState,
    },
    LetsEncryptProgress {
        /// `None` when no order was made since the daemon started.
        progress: Option<crate::acme::AcmeProgress>,
    },
    Cron {
        runs: Vec<crate::cron::CronRun>,
    },
    /// The newest lines a task wrote; empty when it wrote none.
    CronLog {
        text: String,
    },
    /// The operation succeeded; `body_len` bytes follow.
    Files {
        body_len: u64,
    },
    ServerImport {
        state: crate::migrate::ImportState,
    },
    Fetch {
        state: crate::fetch::FetchState,
    },
    Runs {
        runs: Vec<crate::admin::Run>,
        text: String,
        /// Where the next piece starts, when there is more.
        next: Option<u64>,
    },
    Error {
        code: ErrorCode,
        message: String,
    },
}

/// The outcome of a full rebuild. An error is a short message that is safe to
/// show; no path, command or secret is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RebuildReport {
    /// Why the server configuration failed, if it did.
    pub server_error: Option<String>,
    pub sites: Vec<SiteRebuild>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteRebuild {
    pub site_user: String,
    pub domain: String,
    pub error: Option<String>,
}

impl RebuildReport {
    pub fn failures(&self) -> usize {
        usize::from(self.server_error.is_some())
            + self
                .sites
                .iter()
                .filter(|site| site.error.is_some())
                .count()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("IPC transport failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("IPC frame exceeds {MAX_FRAME_BYTES} bytes")]
    TooLarge,
    #[error("IPC peer closed the connection in the middle of a frame")]
    Truncated,
    #[error("IPC frame is not a valid message: {0}")]
    Decode(#[from] serde_json::Error),
}

/// Reads one message. `Ok(None)` means the peer closed the connection cleanly.
pub async fn read_message<R, T>(reader: &mut R) -> Result<Option<T>, FrameError>
where
    R: AsyncBufRead + Unpin,
    T: DeserializeOwned,
{
    let mut frame = Vec::new();
    let mut limited = (&mut *reader).take(MAX_FRAME_BYTES as u64);
    if limited.read_until(b'\n', &mut frame).await? == 0 {
        return Ok(None);
    }
    if frame.last() != Some(&b'\n') {
        return Err(if frame.len() >= MAX_FRAME_BYTES {
            FrameError::TooLarge
        } else {
            FrameError::Truncated
        });
    }
    Ok(Some(serde_json::from_slice(&frame)?))
}

pub async fn write_message<W, T>(writer: &mut W, message: &T) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
    T: Serialize,
{
    // Compact JSON escapes newlines inside strings, so '\n' only ends frames.
    let mut frame = serde_json::to_vec(message)?;
    frame.push(b'\n');
    if frame.len() > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge);
    }
    writer.write_all(&frame).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::BufReader;

    async fn read_from(bytes: &[u8]) -> Result<Option<DaemonRequest>, FrameError> {
        read_message(&mut BufReader::new(bytes)).await
    }

    #[tokio::test]
    async fn messages_round_trip_one_per_line() {
        let mut wire = Vec::new();
        let first = DaemonRequest::Ping;
        let second = DaemonRequest::ApplyVhost {
            site_id: SiteId::new(3).unwrap(),
        };
        write_message(&mut wire, &first).await.unwrap();
        write_message(&mut wire, &second).await.unwrap();
        assert_eq!(wire.iter().filter(|b| **b == b'\n').count(), 2);

        let mut reader = BufReader::new(wire.as_slice());
        for expected in [Some(first), Some(second), None] {
            let got: Option<DaemonRequest> = read_message(&mut reader).await.unwrap();
            assert_eq!(got, expected);
        }
    }

    #[test]
    fn wire_format_is_stable() {
        assert_eq!(
            serde_json::to_string(&DaemonRequest::ApplyServerConfig).unwrap(),
            r#"{"op":"apply_server_config"}"#
        );
        let json = serde_json::to_string(&DaemonRequest::ApplyCage {
            site_id: SiteId::new(9).unwrap(),
        })
        .unwrap();
        assert_eq!(json, r#"{"op":"apply_cage","site_id":9}"#);
    }

    #[tokio::test]
    async fn unknown_operations_fields_and_invalid_ids_are_rejected() {
        for line in [
            r#"{"op":"shell","cmd":"id"}"#,
            r#"{"op":"apply_vhost","site_id":1,"extra":true}"#,
            r#"{"op":"apply_vhost","site_id":0}"#,
            "not json",
        ] {
            let result = read_from(format!("{line}\n").as_bytes()).await;
            assert!(matches!(result, Err(FrameError::Decode(_))), "{line}");
        }
    }

    #[tokio::test]
    async fn oversized_and_truncated_frames_are_rejected() {
        let oversized = vec![b'a'; MAX_FRAME_BYTES + 10];
        assert!(matches!(
            read_from(&oversized).await,
            Err(FrameError::TooLarge)
        ));

        let truncated = br#"{"op":"ping"}"#;
        assert!(matches!(
            read_from(truncated).await,
            Err(FrameError::Truncated)
        ));
    }
}
