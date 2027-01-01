# Security and users

## Users
**Users → New user**: name, password, role, maximum number of sites, assigned sites. **Change access** edits them later.

## Roles
**Admin Area → Roles and permissions**: create a role (e.g. Support) and allow "view all sites" or "manage all sites". Viewing does not open files, logs or SSH keys.

## Helping a customer
- **Sign in as:** the button on a site manager's row; you see what they see for 60 minutes. A bar says whose account you are in; **Log out** returns you to yours.
- **One-time support link:** enter your password and create a link; it works once within an hour, optionally from one IP only. It opens **your** account, so give it only to someone you trust.

Changes made either way are logged under who made them.

## Site security tab
- **Password protection** (HTTP Basic Auth)
- **IP rules:** allow / block
- **Hardening:** security headers, HSTS, block `xmlrpc.php`
- **Only Cloudflare traffic**

## What happens by itself
- Each site has its own user and systemd sandbox; sites cannot see each other or the panel.
- The web panel has no root rights.
- Dangerous changes ask for your password again, as do adding or removing a passkey and creating an API key (with the two-factor code).
- Access is taken back when an account is removed, demoted or reset. SSH keys and FTP accounts added before 1.4.15 are not tied to who added them: check them by hand when removing a user.
- **File integrity watch:** a critical alert if the panel's programs, sshd, sudoers, cron or root's keys change. If it was you: `sudo acpalius-cli integrity accept`.
- Disk warning at 85 %, old temporary files cleared at 92 %.
- Services that fall are restarted.
