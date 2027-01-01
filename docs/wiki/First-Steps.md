# First steps

The first-run window and the [server health](Server-Health-and-Tools) score on the dashboard show what is missing. Recommended order:

## 1. Give the panel a domain and HTTPS
**Admin Area → Settings → Server identity**. Type your domain in "Server name (hostname)"; below it the panel shows whether the name points to this server. If it does, press **"Get SSL and switch to this name"**. The panel moves to HTTPS and port 8870 closes. Manual setup lets you pick a port and your own certificate.

> Until then the panel uses its own certificate and the browser warns. Do not put this off.

## 2. Turn on two-factor login
User menu → **Two-factor login**. Enter your password, scan the QR code, type the code. Keep the **recovery codes**: each signs you in once if you lose your phone.

## 3. Add a passkey if you like
**Account → Passkeys**. Sign in with a fingerprint, face or security key. Needs the HTTPS name.

## 4. Turn on the firewall
**Admin Area → Security**. SSH, 80 and 443 always stay open. A change you do not confirm with **"Keep this change"** within a minute is undone, so you cannot lock yourself out.

## 5. Create a site and set up backups
[Sites](Sites) and [Backups](Backups-and-Scans).
