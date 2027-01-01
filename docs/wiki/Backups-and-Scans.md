# Backups and malware scans

## Where backups go (admin)
**Admin Area → Backups**: **this server (a folder)**, **AWS S3** or **Cloudflare R2**. Keys are stored encrypted; **"Test this place"** checks them. Backups are encrypted and incremental (restic). Add a place off the server. The same page sets the automatic schedule, the time window and how many backups to keep.

## A site's backups
**Backups** tab → **Back up now** (files and databases, or one of them). For each backup:
- **Restore**: a safety copy of the present state is taken first.
- **Prepare download**: the file is kept for one hour.
- **Delete**

A new site has **Back this site up automatically every day** ticked (last five, on this server). This does not replace a copy off the server.

## Keep the secret key
Backup passwords derive from the server's secret key. Store it away from the server:

```bash
sudo acpalius-cli secret-key export     # keep it somewhere safe
sudo acpalius-cli secret-key import     # on a new server
```

## Malware scan
Linux Malware Detect: every file, what changed lately, or one folder. Administrators can set a nightly scan. One site can also be scanned every day on its own: tick **Scan this site every day** when adding it or on its **Security** tab; it runs at the server’s scan hour (03:00 unless changed). It only reports; nothing is deleted.

A failed nightly scan writes an event, sends a notification and warns on Server health. Flagged files are also e-mailed to the site's owner.
