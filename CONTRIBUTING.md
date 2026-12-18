# Contributing to ACpalius · Katkı rehberi

**English** first, **Türkçe** below.

## English

Thank you for helping. ACpalius is a security-sensitive project (it runs as root on servers), so a few rules are firm.

### Build and check

```bash
# Ubuntu 24.04, Rust (stable) installed with rustup
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

All three must pass before a pull request is merged. Tests use test doubles for `systemctl`, `openresty`, Cloudflare and the ACME server; no root or real server is needed.

### Rules for code

- **Never** use `sh -c` or `bash -c`, and never build a command by joining strings with user input. Use `tokio::process::Command` with an argument array. Validate every input with the typed validators in `acpalius-core`.
- **No `.unwrap()` or `.expect()`** in production code. Use `thiserror` types and `tracing`.
- The web process stays unprivileged. A system change is a *typed* IPC request that the daemon re-validates; the web side never sends a path, a command or config text (the few documented exceptions are listed in `docs/DECISIONS.md`).
- Configuration files are written atomically (temporary file, `fsync`, syntax test, `rename`, reload).
- `state.db` is the source of truth: a new setting needs a migration, and the daemon must be able to rebuild its files from it.
- The interface has **no CDN and no Node.js**. New assets are vendored into `crates/acpalius-web/assets/` with their licence recorded in `VENDORED.md`.
- Every user-visible text has an English and a Turkish version (`crates/acpalius-web/src/i18n.rs`).
- Do not copy code, templates or assets from closed-source panels. Everything here is written from scratch under the MIT licence.
- Work one phase at a time, with tests for each new module.

### Pull requests

Describe what changed and why, add tests, and keep the change focused. For anything security related, read [SECURITY.md](SECURITY.md) first.

## Türkçe

Katkınız için teşekkürler. ACpalius güvenlik açısından hassas bir projedir (sunucularda root olarak çalışır), bu yüzden bazı kurallar kesindir.

### Derleme ve denetim

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Çekme isteği birleştirilmeden önce üçü de geçmelidir. Testler `systemctl`, `openresty`, Cloudflare ve ACME sunucusu için sahte nesneler kullanır; root veya gerçek sunucu gerekmez.

### Kod kuralları

- **Asla** `sh -c` veya `bash -c` kullanmayın; kullanıcı girdisini string birleştirmeyle komuta vermeyin. `tokio::process::Command` ve argüman dizisi kullanın. Her girdiyi `acpalius-core` içindeki tipli doğrulayıcılardan geçirin.
- Üretim kodunda **`.unwrap()` ve `.expect()` yok**. `thiserror` tipleri ve `tracing` kullanın.
- Web süreci yetkisiz kalır. Sistemde değişiklik *tipli* bir IPC isteğidir ve daemon onu yeniden doğrular; web tarafı yol, komut veya config metni göndermez (belgelenmiş birkaç istisna `docs/DECISIONS.md` içindedir).
- Yapılandırma dosyaları atomik yazılır (geçici dosya, `fsync`, sözdizimi sınaması, `rename`, reload).
- `state.db` doğruluk kaynağıdır: yeni bir ayar migration ister ve daemon dosyalarını ondan yeniden üretebilmelidir.
- Arayüzde **CDN ve Node.js yoktur**. Yeni dosyalar `crates/acpalius-web/assets/` içine alınır, lisansları `VENDORED.md`'ye yazılır.
- Kullanıcıya görünen her metnin İngilizce ve Türkçe sürümü olur (`crates/acpalius-web/src/i18n.rs`).
- Kapalı kaynaklı panellerden kod, şablon veya görsel kopyalamayın. Buradaki her şey MIT lisansıyla sıfırdan yazılmıştır.
- Aynı anda tek faz üzerinde çalışın; her yeni modül için test yazın.

### Çekme istekleri

Neyin neden değiştiğini yazın, test ekleyin, değişikliği odaklı tutun. Güvenlikle ilgili her şey için önce [SECURITY.md](SECURITY.md) dosyasını okuyun.
