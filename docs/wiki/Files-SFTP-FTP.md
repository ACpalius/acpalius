# Files, SFTP and FTP

## File Manager
Upload (drag and drop), new file or folder, edit (code editor, syntax check, find and replace), download, rename, copy/cut/paste, permissions, **compress** and **extract**, search by name or content, hidden files, **repair ownership**. Everything runs as the site's own user and cannot leave the site folder. Use SFTP for large files.

## SFTP (recommended)
**SFTP** tab → add your public key (the `.pub` line).

```bash
ssh-keygen -t ed25519            # on your computer, if you have no key
sftp SITE_USER@SERVER-IP
```

Password login is off and site users have no shell.

## FTP
FTP is the second way in, for those who need it: SFTP stays the default and FTP (always over TLS) is there when a client or plugin needs it. An administrator switches it on under **Admin Area → Settings → FTP server**. On the site, **Add an FTP account**: user, password, and the folder it may reach (the whole project or one folder). FTP over TLS is required by default. Passive ports: 40000–40049.
