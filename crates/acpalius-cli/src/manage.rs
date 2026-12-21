//! Accounts and sites from the shell: the same changes the panel makes, for
//! scripts and for when the panel cannot be opened.

use std::io::{self, BufRead, Write};
use std::path::Path;
use std::time::Duration;

use acpalius_core::acme::{AcmeMethod, AcmePlan};
use acpalius_core::certificate::{ChainPem, PrivateKeyPem};
use acpalius_core::db::{DbError, SqlitePool, accounts, panel};
use acpalius_core::ipc::{DaemonRequest, DaemonResponse};
use acpalius_core::models::{JobKind, Role, Site};
use clap::Subcommand;

use crate::daemon;

/// Let's Encrypt is polled while it checks the domain.
const ORDER_WAIT: Duration = Duration::from_secs(300);

#[derive(Debug, thiserror::Error)]
pub enum ManageError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Daemon(#[from] daemon::DaemonError),
    #[error("no such site: {0}")]
    NoSuchSite(String),
    #[error("no such user: {0}")]
    NoSuchUser(String),
    #[error("the last administrator cannot be removed")]
    LastAdmin,
    #[error("stopped: nothing was changed")]
    Declined,
    #[error("the certificate or key is not usable: {0}")]
    Certificate(String),
    #[error("no administrator has an e-mail address; Let's Encrypt needs one (Account page)")]
    NoEmail,
    #[error("the daemon refused: {0}")]
    Refused(String),
}

#[derive(Subcommand)]
pub enum Users {
    /// List the panel's accounts
    List,
    /// Remove an account and its sessions; the last administrator stays
    Delete {
        username: String,
        /// Do not ask
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
pub enum Sites {
    /// List the sites
    List,
    /// Delete a site with its files, database and user
    Delete {
        domain: String,
        /// Do not ask
        #[arg(long)]
        yes: bool,
    },
    /// Install a certificate you already have
    InstallCertificate {
        domain: String,
        /// The private key (PEM)
        #[arg(long)]
        private_key: std::path::PathBuf,
        /// The certificate, with its chain if it has one (PEM)
        #[arg(long)]
        certificate: std::path::PathBuf,
    },
    /// Get and install a Let's Encrypt certificate; it is renewed by itself
    LetsEncrypt {
        domain: String,
        /// Only the domain itself, not www.
        #[arg(long)]
        no_www: bool,
        /// Prove the domain with a TXT record in your Cloudflare account
        #[arg(long)]
        dns: bool,
        /// The administrator whose e-mail address and Cloudflare account are used
        #[arg(long)]
        admin: Option<String>,
    },
}

fn ask(question: &str) -> Result<(), ManageError> {
    print!("{question} Type yes to go on: ");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    if line.trim() == "yes" {
        Ok(())
    } else {
        Err(ManageError::Declined)
    }
}

async fn find(pool: &SqlitePool, domain: &str) -> Result<Site, ManageError> {
    let wanted = domain.trim().to_ascii_lowercase();
    panel::list_sites(pool)
        .await?
        .into_iter()
        .find(|site| site.domain.as_str() == wanted)
        .ok_or(ManageError::NoSuchSite(wanted))
}

pub async fn users(pool: &SqlitePool, command: Users) -> Result<(), ManageError> {
    match command {
        Users::List => {
            for account in accounts::list_users(pool).await? {
                println!(
                    "{}\t{}\t2fa:{}",
                    account.username,
                    account.role.as_str(),
                    if account.two_factor { "on" } else { "off" }
                );
            }
            Ok(())
        }
        Users::Delete { username, yes } => {
            let user = accounts::find_user(pool, &username)
                .await?
                .ok_or_else(|| ManageError::NoSuchUser(username.clone()))?;
            if !yes {
                ask(&format!("Remove the account '{username}'?"))?;
            }
            match accounts::delete_user(pool, user.id).await {
                Ok(()) => {}
                Err(DbError::Conflict) => return Err(ManageError::LastAdmin),
                Err(error) => return Err(error.into()),
            }
            println!("Account '{username}' removed.");
            Ok(())
        }
    }
}

/// The administrator whose account orders the certificate.
async fn orderer(pool: &SqlitePool, admin: Option<&str>) -> Result<i64, ManageError> {
    for account in accounts::list_users(pool).await? {
        let wanted = admin.is_none_or(|name| name == account.username.as_str());
        if wanted
            && account.role == Role::Admin
            && accounts::email(pool, account.id).await?.is_some()
        {
            return Ok(account.id);
        }
    }
    Err(ManageError::NoEmail)
}

fn answered(reply: DaemonResponse) -> Result<(), ManageError> {
    match reply {
        DaemonResponse::Error { message, .. } => Err(ManageError::Refused(message)),
        _ => Ok(()),
    }
}

pub async fn sites(pool: &SqlitePool, socket: &Path, command: Sites) -> Result<(), ManageError> {
    match command {
        Sites::List => {
            for site in panel::list_sites(pool).await? {
                println!(
                    "{}\t{}\t{}",
                    site.domain,
                    site.site_user,
                    site.status.as_str()
                );
            }
            Ok(())
        }
        Sites::Delete { domain, yes } => {
            let site = find(pool, &domain).await?;
            if !yes {
                ask(&format!(
                    "Delete {} with all its files and its database? This cannot be undone.",
                    site.domain
                ))?;
            }
            panel::request_site_job(pool, site.id, JobKind::DeleteSite).await?;
            println!(
                "{} is being deleted; the daemon finishes it in the background.",
                site.domain
            );
            Ok(())
        }
        Sites::InstallCertificate {
            domain,
            private_key,
            certificate,
        } => {
            let site = find(pool, &domain).await?;
            let chain = ChainPem::parse(&std::fs::read_to_string(certificate)?)
                .map_err(|problem| ManageError::Certificate(problem.code().to_owned()))?;
            let key = PrivateKeyPem::parse(&std::fs::read_to_string(private_key)?)
                .map_err(|problem| ManageError::Certificate(problem.code().to_owned()))?;
            let request = DaemonRequest::InstallCertificate {
                site_id: site.id,
                chain,
                key,
            };
            answered(daemon::call(socket, request, ORDER_WAIT).await?)?;
            println!("Certificate installed for {}.", site.domain);
            Ok(())
        }
        Sites::LetsEncrypt {
            domain,
            no_www,
            dns,
            admin,
        } => {
            let site = find(pool, &domain).await?;
            let user_id = orderer(pool, admin.as_deref()).await?;
            let method = if dns {
                AcmeMethod::Dns
            } else {
                AcmeMethod::Http
            };
            let plan = AcmePlan::new(method, !no_www, false)
                .ok_or_else(|| ManageError::Refused("that way of proving the domain".into()))?;
            println!(
                "Asking Let's Encrypt for {}; this can take a minute.",
                site.domain
            );
            let request = DaemonRequest::IssueLetsEncrypt {
                user_id,
                site_id: site.id,
                plan,
            };
            answered(daemon::call(socket, request, ORDER_WAIT).await?)?;
            println!(
                "Certificate installed for {}. It renews itself.",
                site.domain
            );
            Ok(())
        }
    }
}
