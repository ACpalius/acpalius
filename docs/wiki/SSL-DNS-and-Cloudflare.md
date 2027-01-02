# SSL, DNS and Cloudflare

## Let's Encrypt
**SSL/TLS** tab → how the domain is proven:
- **A file on port 80 (HTTP-01):** the domain must point at the server.
- **A Cloudflare DNS record (DNS-01):** needs a Cloudflare token; the only way to get a **wildcard**.

"Include www" is ticked by default; untick it when `www` does not point at the server or the site's www setting is off ([Troubleshooting](Troubleshooting)). A progress bar shows the percent and the step. On failure the `Let's Encrypt: ...` line gives the real reason.

**Behind Cloudflare's proxy (orange cloud):** with your Cloudflare account connected the domain is proven by a DNS record. Without it, a site with no certificate answers the proof on port 443 too; Cloudflare's "Full (strict)" mode still needs the account. With the orange cloud on, visitors see Cloudflare's certificate. Certificates the panel obtained renew themselves from 30 days before they end, retried every 12 hours; a failure shows on the page and in notifications, and you can press the button to get one yourself. Uploaded certificates are not renewed. Then turn on **"Redirect HTTP to HTTPS"**.

## Cloudflare Origin CA
Behind Cloudflare you can issue a long-lived Origin certificate (15 years, 1 year, 90 days). The **encryption mode** is changed on the same tab.

## Your own certificate
Paste the chain and private key (PEM); the panel checks and installs them.

## Cloudflare account
**Account → Cloudflare account**: enter your API token, **Verify and save**. It is stored encrypted and used only on the zone of the site you act on. Each user has their own.

Token permissions: Zone:Read, DNS:Edit; plus the ones for SSL and email routing if you use them.

## DNS records
**DNS** tab: add, change, delete, proxy on/off, sync with Cloudflare. MX records take a priority.

## Email routing
ACpalius runs no mail server. With Cloudflare Email Routing you create addresses that forward to a real mailbox (the destination must be verified).

## Only Cloudflare traffic
Turned on under **Security**, it refuses requests that did not come through Cloudflare.
