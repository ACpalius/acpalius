# Decisions

What was chosen, and why. Read this before asking for something to be added or
changed.

## Architecture

- **The web panel has no privileges.** A hole in the interface must not be a
  hole in the server. The root daemon takes typed requests over a Unix socket,
  checks who is calling and validates every value again.
- **One source of truth.** `state.db` describes the server; every generated file
  can be written again from it. Nothing is configured by editing files.
- **One sandbox per site.** Own user, own PHP-FPM, own limits. No shared pools
  and no shared Redis.
- **No shell.** Programs are started with argument lists.

## Security choices

- **Passkeys without attestation.** The browser gives the public key; which
  device made it is of no use to a panel.
- **The server's secret key is exported, not rotated.** Backup passwords derive
  from it; a rotation would leave old backups unreadable.
- **Integrity watch is built in**, not AIDE: a short list of the files that
  decide who has root, hashed into a file only root writes.
- **Restic is confined with Landlock**, so a backup tool cannot write outside
  its work folders.

## Updates

- **Releases are signed with ed25519**, checked with `openssl`, which every
  server has. No new dependency.
- **Only root downloads.** The panel asks for an update; it never handles the
  file, so there is nothing for it to tamper with and no second check to make.
- **Rollback instead of hope.** The previous programs and the database are kept
  until the new version has started.

## Not added

| Request | Why not |
|---|---|
| Editor for `php.ini`, `my.cnf` or the web server configuration | A text box that root obeys is root access. Typed fields with allow-lists do the job. |
| Mail server, DNS server | Large, hard to secure and run well elsewhere. Cloudflare's API covers DNS. |
| Docker, Podman, Supervisor | systemd already isolates and supervises. |
| Antivirus daemon | Memory hungry; Linux Malware Detect on a schedule is enough. |
| Node.js and Python sites | A different product. ACpalius does PHP, static sites and reverse proxies well. |
| Shell or web terminal for site users | SFTP by key covers file access without opening a shell. |
| Content-Security-Policy switch | Differs too much between applications; a wrong one breaks the site silently. |
| Web Push notifications | ntfy gives the same push with no keys to keep and no service worker. |
| A panel that reaches into the old server to import it | It would need root on a server we cannot test against. `acpalius-cli import` takes files and a dump from anywhere. |
| An API for every screen | The API is for provisioning and monitoring (billing systems). A test keeps its description equal to its routes. |
| Hosted demo | The demo build exists (`--features demo`); running a public server is not part of the project. |
