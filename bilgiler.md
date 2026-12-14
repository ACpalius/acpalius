# ACpalius: geliştirici bilgileri

ACpalius, Rust ile yazılan bir sunucu yönetim (hosting) panelidir. Her siteyi kendi Linux kullanıcısı, kendi PHP-FPM servisi ve systemd kafesi içinde, diğer sitelerden yalıtılmış olarak çalıştırır. Konteyner kullanmaz. Hedef platform Ubuntu 24.04'tür.

Lisans MIT'dir. Depo, proje tamamlanana kadar kapalı (private) kalacaktır; `LICENSE` dosyası açılmadan önce eklenecektir.

## Durum

| Faz | Kapsam | Durum |
|-----|--------|-------|
| 1 | Çekirdek ve kafes | Tamamlandı; Ubuntu 24.04'te uçtan uca denendi |
| 2 | Web paneli ve site yönetimi | Planlandı |
| Sonrası | Veritabanları, Redis, SSL ve Cloudflare, Git deploy, yedekleme, izleme | Henüz planlanmadı |

**Faz 2 planı**

- `acpalius-web`: giriş (Argon2id), TOTP 2FA, hız sınırı, API anahtarları.
- Site oluşturma, listeleme ve silme API'si; işler `jobs` kuyruğundan daemon'a geçer.
- SFTP SSH anahtarı yönetimi (arayüz ve API).
- Binary içine gömülü HTMX + Alpine arayüzü; sunucuda Node.js gerekmez.
- Türkçe ve İngilizce dil seçeneği. Arayüz metinleri baştan çeviri anahtarlarıyla yazılır; şablonlara doğrudan metin gömülmez.
- SSL gelene kadar panel yalnızca `127.0.0.1` üzerinde dinler (SSH tüneliyle erişilir).

## Mimari

```
acpalius-web (yetkisiz)  ──Unix soketi──>  acpalius-daemon (root)
                                               │
          state.db (SQLite, WAL)  <────────────┘
```

| Crate | Görevi |
|-------|--------|
| `acpalius-core` | Modeller, doğrulayıcılar, IPC protokolü, SQLite katmanı |
| `acpalius-daemon` | Root yetkili işlemler: vhost, kafes, sunucu ayarları, IPC sunucusu |
| `acpalius-web` | Web arayüzü ve API (şimdilik boş) |
| `acpalius-cli` | Acil durum ve kurulum aracı (şimdilik boş) |

Diğer klasörler: `migrations/` (SQLx), `templates/` (Askama ile derleme zamanında kontrol edilen config şablonları), `scripts/` (kurulum ve uçtan uca test).

### IPC protokolü

`/run/acpalius/daemon.sock` (0660, grup `acpalius`) üzerinden satır başına bir JSON nesnesi:

| İstek | Yaptığı |
|-------|---------|
| `{"op":"ping"}` | Sürüm ve canlılık kontrolü |
| `{"op":"apply_server_config"}` | OpenResty ana config'i, SFTP kuralları, bildirim unit'i |
| `{"op":"apply_cage","site_id":1}` | Kullanıcı, dizinler, FPM pool'u, systemd unit'i; servisi etkinleştirip başlatır |
| `{"op":"apply_vhost","site_id":1}` | Sitenin OpenResty vhost'u |

### Sunucudaki yerler

| Yol | İçerik |
|-----|--------|
| `/var/lib/acpalius/state.db` | Tek doğruluk kaynağı |
| `/srv/sites/site_<id>/` | `releases/`, `shared/`, `current`, `tmp/`, `logs/` |
| `/etc/acpalius/` | Üretilen vhost ve FPM pool'ları, SFTP açık anahtarları |
| `/var/log/acpalius/` | OpenResty logları (root sahipliğinde) |

## Değişmez kurallar

- **Yetki ayrımı:** web süreci root olmadan çalışır. Sistem işlemlerini yalnızca daemon, tipli IPC istekleriyle yapar.
- **Shell yok:** alt süreçler yalnızca argüman dizisiyle çağrılır; `sh -c` ve `bash -c` kullanılmaz. Her girdi işlemden önce tipli doğrulayıcıdan geçer.
- **Atomik yazma:** config dosyaları `.tmp` → `fsync` → sözdizimi testi → `rename` → reload sırasıyla değiştirilir; hata olursa önceki sürüm geri gelir.
- **State-to-config:** sunucudaki her config `state.db`'den yeniden üretilebilmelidir.
- **Hata yönetimi:** üretim kodunda `unwrap()` ve `expect()` yoktur; hatalar `thiserror` ile tiplenir, `tracing` ile loglanır.
- **İzolasyon:** siteler arasında ortak FPM havuzu veya Redis olmaz. Site kullanıcılarının kabuğu `/usr/sbin/nologin`'dir; erişim yalnızca chroot'lu SFTP iledir.
- **Kullanılmayacaklar:** Docker, Podman, Supervisor, ClamAV, Postfix, Dovecot, Rspamd, PowerDNS, CSF.
- **PHP:** yalnızca 8.3 ve 8.4+. 8.2 ve öncesi desteklenmez.
- **Özgün kod:** CloudPanel veya başka bir kapalı kaynak panelin kodu, şablonu ya da dosya yapısı kopyalanmaz.

## Güvenlik kararları

- OpenResty logları site dizinine değil `/var/log/acpalius/` altına yazılır; aksi halde site kullanıcısı symlink ile root'a başka dosyalara yazdırabilir.
- FPM soketine OpenResty erişimi `listen.acl_users` ile verilir. Site kullanıcıları ortak bir gruba eklenmez.
- IPC istekleri yalnızca `site_id` taşır; daemon ayarları `state.db`'den okuyup yeniden doğrular.
- `openresty -t`, adayı içeren geçici bir ana config kopyasıyla çalıştırılır (`.tmp` dosyası `include *.conf` kapsamına girmez).
- SFTP yalnızca SSH anahtarıyla açıktır; chroot kuralları `Match User site_*` ile uygulanır.
- Root, site kullanıcısına ait dizinlerin içine inmez; bu işlemler (`php-fpm -t` dahil) `runuser` ile o kullanıcı olarak yapılır.
- Laravel'de `/storage/` yalnızca statik dosya sunar, altındaki PHP dosyaları 404 döner. Symfony'de `storage/` tamamen kapalıdır. `.env`, `.git`, `composer.*` ve `var/` her ikisinde kapalıdır.

## Geliştirme

Rust 1.94 veya üstü gerekir. SQL sorguları derleme zamanında kontrol edilir; `build.rs` bunun için migration'lardan geçici bir veritabanı üretir.

Bir değişiklik, şu üçü temiz geçmeden bitmiş sayılmaz:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Proje Windows'ta da derlenir, ama soket sunucusu ve daemon girişi yalnızca Linux'ta derlenir. Bu yüzden kontroller Linux'ta (veya WSL'de) da çalıştırılmalıdır.

Her yeni modül birim testiyle gelir; sistem komutları `CommandRunner` trait'i üzerinden taklit edilir.

### Uçtan uca test

**Yalnızca silinebilir bir Ubuntu 24.04 sunucusunda** çalıştırın; sunucu ayarlarını değiştirir.

```bash
sudo bash scripts/dev-setup-ubuntu.sh --with-rust
. ~/.cargo/env && cargo build --release -p acpalius-daemon
sudo bash scripts/smoke-test.sh --yes-this-server-is-disposable
# sunucuyu yeniden başlatın
sudo bash scripts/smoke-test.sh --after-reboot
```

## Bilinen eksikler

- Yalnızca HTTP; SSL yoktur.
- Site eklemek ve silmek için API yoktur; test betiği kayıtları `sqlite3` ile ekler.
- SFTP anahtarları elle yerleştirilir.
- Web süreci için `state.db` yazma izni henüz ayarlanmamıştır.
- Hata bildirimi yalnızca journal'a yazar.
- FrankenPHP çalışma modu henüz desteklenmez.
- Uçtan uca test yalnızca PHP 8.3/8.4 kurulumunu destekler.
