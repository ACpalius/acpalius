# Files, SFTP and FTP

## File Manager
Upload (drag and drop), new file or folder, edit (code editor, syntax check, find and replace), download, rename, copy/cut/paste, permissions, **compress** and **extract**, search by name or content, hidden files, **repair ownership**. Everything runs as the site's own user and cannot leave the site folder. Use SFTP for large files.

## Import from another server
**Import** in the file manager: paste an HTTP, HTTPS or FTP address, choose the folder and file name, and the server downloads it itself, so a large file does not pass through your computer. Options: overwrite, unpack the archive, scan for malware (under the site's public folder). Progress is shown and the download can be cancelled; you may leave the page. It runs as the site's user, one per site and four on the server.

## SFTP (recommended)
**SSH/FTP** tab → add your public key (the `.pub` line).

```bash
ssh-keygen -t ed25519            # on your computer, if you have no key
sftp SITE_USER@SERVER-IP
```

Password login is off and site users have no shell.

## FTP
FTP is the second way in, for those who need it: SFTP stays the default and FTP (always over TLS) is there when a client or plugin needs it. An administrator switches it on under **Admin Area → Settings → FTP server**. On the site, **Add an FTP account**: user, password, and the folder it may reach (the whole project or one folder). FTP over TLS is always required; there is no switch for plain FTP. "New password" makes a strong one and shows it once. Passive ports: 40000–40049. A password must be at least 12 characters. Total and per-address connections and the idle time are set under **Settings → FTP server** (or Service settings); Pure-FTPd can be started and stopped from the services list.
