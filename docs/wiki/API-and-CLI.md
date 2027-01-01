# API and command line

## API key
**Admin Area → Security → API keys**: read only, or read and change, with allowed IP addresses. The key is shown once.

```bash
curl -H "Authorization: Bearer acp_..." https://panel.example.com/api/v1/sites
```

## Endpoints (`/api/v1`)

| Endpoint | Purpose |
|---|---|
| `GET /sites`, `POST /sites` | List, create |
| `GET /sites/{id}`, `DELETE /sites/{id}` | Show, delete |
| `POST /sites/{id}/suspend`, `/resume` | Suspend, resume |
| `PUT /sites/{id}/limits` | Resource limits |
| `POST /sites/{id}/sso` | One-use sign-in link for the site's manager, five minutes |
| `GET/POST /sites/{id}/ssh-keys`, `DELETE .../{key_id}` | SFTP keys |
| `GET/POST /sites/{id}/databases`, `DELETE .../{database_id}` | Databases |
| `GET/PUT /sites/{id}/redis` | Redis |
| `GET /jobs/{id}` | State of a task |
| `GET /metrics` | Prometheus metrics |
| `GET /openapi.json` | API description |

Changes are queued; follow them by the returned `job_id`. Billing systems such as WHMCS can create, suspend, resume, change limits, delete and sign on.

## Command line (`sudo acpalius-cli ...`)

| Command | Purpose |
|---|---|
| `health`, `doctor` | State, look for known breakages |
| `import DOMAIN --files DIR [--sql FILE]` | Move a site in from another server (`--php`, `--memory`) |
| `repair --auto` | Safe fixes |
| `repair --all --yes` / `rebuild-all` | Write every file again from the database |
| `update`, `update --check` | Upgrade, or only check |
| `create-admin NAME`, `reset-password NAME`, `reset-2fa NAME` | Account recovery |
| `setup-token` | First-run address |
| `uninstall [--keep-data]` | Take ACpalius off the server |
| `users list`, `users delete NAME [--yes]` | The panel's accounts |
| `sites list`, `sites delete DOMAIN [--yes]` | The sites |
| `sites lets-encrypt DOMAIN [--no-www] [--dns]` | Let's Encrypt certificate |
| `sites install-certificate DOMAIN --private-key F --certificate F` | A certificate you already have |
| `secret-key export` / `import` | The server's secret key |
| `integrity check` / `accept` | File integrity |

Every command, and where each CloudPanel `clpctl` command went: [CLI.md](../CLI.md).
