# SSL, DNS and Cloudflare

## Let's Encrypt
**SSL/TLS** tab → how the domain is proven:
- **A file on port 80 (HTTP-01):** the domain must point at the server.
- **A Cloudflare DNS record (DNS-01):** needs a Cloudflare token; the only way to get a **wildcard**.

"Include www" is optional. Certificates renew themselves; a failed renewal shows on the page and in notifications. Then turn on **"Redirect HTTP to HTTPS"**.

## Cloudflare Origin CA
Behind Cloudflare you can issue a long-lived Origin certificate (15 years, 1 year, 90 days). The **encryption mode** is changed on the same tab.

## Your own certificate
Paste the chain and private key (PEM); the panel checks and installs them.

## Cloudflare account
**Account → Cloudflare account**: enter your API token, **Verify and save**. It is stored encrypted and used only on the zone of the site you act on. Each user has their own.

## DNS records
**DNS** tab: add, change, delete, proxy on/off, sync with Cloudflare.

## Email routing
ACpalius runs no mail server. With Cloudflare Email Routing you create addresses that forward to a real mailbox (the destination must be verified).

## Only Cloudflare traffic
Turned on under **Security**, it refuses requests that did not come through Cloudflare.
