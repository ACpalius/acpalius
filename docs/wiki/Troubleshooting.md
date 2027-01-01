# Troubleshooting

| Symptom | What to do |
|---|---|
| The panel does not open | `sudo acpalius-cli health`; `journalctl -u acpalius-web -u acpalius-daemon -n 50` |
| Forgot the password | `sudo acpalius-cli reset-password NAME` |
| Lost the phone | A recovery code, else `sudo acpalius-cli reset-2fa NAME` |
| The firewall locked you out | Wait a minute; an unconfirmed change is undone |
| A site is "Failed" | Read the message on its page, **Try setup again** |
| A configuration file broke | `sudo acpalius-cli doctor`, then `repair --auto` |
| "System files changed" | `integrity check`; if it was not you, treat the server as broken into |
| A site cannot reach a service | Set outgoing connections to "log" and read `journalctl -k \| grep acp-egress` |
| Server move cannot connect | Is the old server's SSH port open to the new address (provider firewall included); may root sign in with a password; see [Moving a server](Server-Move) |
| Integrity alert about `README.dpkg-new` | A false alarm of versions before 1.4.18; update the panel |
| A new release does not show | Press the check button on the **Updates** page |
| A bad update | The old version returns by itself; see the log on the **Update** page |

## Moving from another panel
[Migration guide](https://github.com/ACpalius/acpalius/blob/main/docs/MIGRATE.md).

## Help
[Forum](https://www.cpalius.com/tr/forums/forum/acpalius) · [Report a problem](https://github.com/ACpalius/acpalius/issues/new/choose)
