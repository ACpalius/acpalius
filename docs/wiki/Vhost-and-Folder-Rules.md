# Ready-made vhost settings and folder rules

Site → **Vhost** tab (administrators). The editor fills the page; **Ready-made settings** at its top right opens the switches and folder rules. Switch on common settings without editing the file; the panel writes the lines in the right place and checks them before they go live.

## Ready-made settings

**Security:** security headers, HSTS, block `xmlrpc.php`, switch off camera/microphone/location, unknown addresses answer 404 (plain PHP sites; off by default), only the usual request methods, refuse traffic-only crawlers, no hotlinking of your images.

**Speed:** compress text answers; let browsers keep images, styles and scripts for a month (not for reverse proxy sites or sites behind Varnish).

Turning HSTS on also turns on the HTTPS redirect when the site has a certificate.

## Folders and files

| Rule | Effect |
|---|---|
| Hide a folder | The folder cannot be opened from outside |
| Block a file | One file is closed |
| Password-protect a folder | PHP inside it is covered too |
| Open a folder only to one address | An IP or network |
| Redirect a page or file | 301 or 302 |

## Editing by hand
Only `server` blocks for the site's own domain and folders are accepted, tested with `openresty -t`. While edited by hand, the root directory and PHP limits do not change the file. Go back to the generated vhost to undo.

## Error pages
There are English and Turkish pages for errors 400 to 509, for a suspended site and for an unknown host name. A site's own `error_page` lines win.
