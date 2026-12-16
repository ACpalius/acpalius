<div align="center">

<img src="assets/logo.png" alt="ACpalius" width="320">

# ACpalius

**Rust ile yazılmış, açık kaynaklı, kendi sunucunuzda çalışan web barındırma kontrol paneli.**
İzole PHP siteleri, OpenResty, Let's Encrypt, Cloudflare, SFTP, veritabanları ve Redis tek bir küçük panelden yönetilir. Docker yok, sunucuda Node.js yok.

[![CI](https://github.com/ACpalius/acpalius/actions/workflows/ci.yml/badge.svg)](https://github.com/ACpalius/acpalius/actions/workflows/ci.yml)
[![Lisans: MIT](https://img.shields.io/badge/lisans-MIT-C70E2D.svg)](LICENSE)
[![Sürüm](https://img.shields.io/github/v/release/ACpalius/acpalius?color=C70E2D)](https://github.com/ACpalius/acpalius/releases)
[![Rust](https://img.shields.io/badge/rust-2024-orange.svg)](Cargo.toml)
[![Ubuntu 24.04](https://img.shields.io/badge/Ubuntu-24.04%20LTS-E95420.svg)](KURULUM.md)

[English](README.md) · **Türkçe** · [Kurulum](KURULUM.md) · [Forum](https://www.cpalius.com/tr/forums/forum/acpalius) · [Değişiklikler](CHANGELOG.md)

</div>

---

## Tek komutla kurulum

**Boş bir Ubuntu 24.04** sunucuda, root olarak:

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash
```

Kurulum bitince aynı SSH oturumunda panel adresi (`http://SUNUCU-IP:8870`) ekrana yazılır. Adresi tarayıcıda açın: ilk sayfa yöneticinin kullanıcı adını ve parolasını seçmenizi ister (hesap oluşunca kapanır). Panele kısa süre içinde HTTPS'li bir alan adı verin (*Admin Area → Settings → Panel Access*, Let's Encrypt yerleşiktir). Ayrıntılar: [KURULUM.md](KURULUM.md).

## Neden ACpalius

Paylaşımlı PHP panelleri genellikle her şeyi tek havuzda, tek kullanıcıyla ve yetkili büyük bir web uygulamasının arkasında çalıştırır. ACpalius bunun tersine kurulmuştur:

- **Her site bir kafestir.** Kendi Linux kullanıcısı, kendi PHP-FPM servisi, cgroup v2 sınırlı (`MemoryMax`, `CPUQuota`, `TasksMax`) kendi systemd kum havuzu: `ProtectSystem=strict`, `NoNewPrivileges`, sistem çağrısı süzgeci ve özel `/tmp`. İsteğe bağlı olarak Unix soketli kendi Redis'i.
- **Web paneli yetkisizdir.** `acpalius-web` yetkisiz bir kullanıcıyla çalışır. Sisteme dokunan her şeyi `acpalius-daemon` (root) yapar; daemon yalnızca Unix soketinden gelen *tipli* istekleri kabul eder ve yeniden doğrular.
- **Hiçbir zaman shell yok.** Alt süreçler argüman dizisiyle başlatılır. Kullanıcı girdisi `sh -c`'ye ulaşmaz.
- **Atomik yapılandırma.** Vhost, PHP-FPM havuzu, systemd unit ve veritabanı ayarları önce geçici dosyaya yazılır, `fsync` edilir, sözdizimi sınanır (`openresty -t`, `php-fpm -t`) ve ancak sonra `rename` ile yerine geçer. Sınama başarısızsa eski sürüm canlı kalır.
- **Tek doğruluk kaynağı.** Her şey `/var/lib/acpalius/state.db` içindedir (SQLite, WAL). Sunucudaki her dosya buradan yeniden üretilebilir: `acpalius-cli rebuild-all`.
- **Tek ikili dosya, sıfır CDN.** Arayüz (HTMX, uPlot, CodeMirror, yazı tipleri) `rust-embed` ile gömülüdür. Çevrimdışı çalışır, üçüncü taraftan hiçbir şey yüklenmez.

## Özellikler

| Alan | Neler var |
|---|---|
| **Siteler** | Generic PHP, Laravel, Symfony, **WordPress** (WP-CLI ile tek kartta kurulum), **statik HTML** ve **ters vekil** siteleri, her birinin kendi OpenResty şablonu var; PHP 8.3 ve 8.4; site başına kaynak limitleri; askıya alma ve sürdürme; tek tıkla oluşturma ve silme |
| **Web sunucusu** | Şablondan üretilen OpenResty vhost'ları, sertleştirilmiş Laravel ve Symfony konumları (`.env`, `.git`, `composer.*` kapalı), symlink koruması, yöneticiler için vhost'u elle düzenleme (izin listesiyle denetlenir) |
| **SSL/TLS** | Let's Encrypt (HTTP-01, DNS-01, joker, otomatik yenileme), Cloudflare Origin CA, kendi sertifikanız, HTTPS'e zorlama ve panelin kendi alan adı için Let's Encrypt |
| **Cloudflare** | Kullanıcı başına API token'ı: DNS kayıtları, şifreleme modu, Origin sertifikaları, **Email Routing** (kurallar, catch-all, hedef adresler). Token yalnızca işlem yaptığınız sitenin bölgesine dokunur |
| **Dosya ve erişim** | Kod düzenleyicili dosya yöneticisi, yalnızca SSH anahtarlı SFTP (`internal-sftp` + chroot, parola yok, shell yok) |
| **Veritabanları** | MariaDB ve PostgreSQL, her yetki için izole kullanıcı ve veritabanı; site başına Redis; isteğe bağlı Varnish |
| **Dağıtım ve otomasyon** | systemd zamanlayıcısı olarak tipli **cron görevleri** (PHP betiği, Laravel `schedule:run`, Symfony console), şimdi çalıştır, son çıkış kodu; salt okunur **günlük görüntüleyici** (OpenResty ve PHP, son satırlar, süzme, indirme) |
| **Sunucu** | cgroup'lardan canlı CPU, bellek, disk ve süreç görünümü, servis denetimi, nftables güvenlik duvarı, CrowdSec engel yönetimi, performans profilleri, disk bekçisi (%85 uyarı, %92 acil temizlik), bildirimler (Telegram, Discord, webhook, SMTP) |
| **Kullanıcılar** | Roller (Admin, Site Manager), Argon2id parolalar, isteğe bağlı TOTP iki adımlı giriş, IP izin listeli API anahtarları, denetim kaydı, Türkçe ve İngilizce arayüz |
| **Kurtarma** | `acpalius-cli health`, `rebuild-all`, `create-admin`, `reset-2fa` |

## Mimari

```text
 Tarayıcı ──HTTP──▶ acpalius-web  (yetkisiz, Axum + HTMX arayüz + REST API)
                        │  tipli IPC, Unix soketi /run/acpalius/daemon.sock
                        ▼
                  acpalius-daemon (root) ──▶ systemd · OpenResty · PHP-FPM · MariaDB · PostgreSQL
                        │                     Redis · Varnish · nftables · CrowdSec · Cloudflare API
                        ▼
              /var/lib/acpalius/state.db  (SQLite WAL, tek doğruluk kaynağı)
```

Panel, alan adı verilene kadar 8870 portunda dinler; böylece yeni bir sunucuya hemen girilebilir (düz HTTP: kısa süre içinde *Admin Area → Settings → Panel Access* bölümünden alan adı ve HTTPS verin). Alan adı verilince OpenResty ve TLS'nin arkasına geçer, yalnızca loopback'te dinler ve 8870 portunu kapatır. Sunucuda barındırılan siteler ona hiçbir zaman erişemez. Daemon, sokette kimin olduğunu çekirdeğe sorar (`SO_PEERCRED`): web süreci hiçbir zaman tam yeniden üretim isteyemez.

## Gereksinimler

- Ubuntu 24.04 LTS, amd64 veya arm64, **boş** (nginx veya Apache çalışmıyor olmalı)
- root erişimi, 2 GB RAM önerilir (daha küçük sunucularda geçici takas dosyası açılır), ilk derleme için 6 GB boş disk
- Sunucudan internet erişimi

## Durum

1.0.0 ilk sürümdür. Kod yüzlerce otomatik testle kapsanır ve ana akışlar Ubuntu 24.04 üzerinde duman testinden geçmiştir. Üçüncü taraflara bağlı parçalar (Let's Encrypt, Cloudflare Email Routing, kotalı gerçek diskler) gerçek sunucularda henüz geniş çapta denenmemiştir. **Önce bir test sunucusunda deneyin** ve sizi şaşırtan her şey için [sorun açın](https://github.com/ACpalius/acpalius/issues/new/choose). Bilinen eksikler [`bilgiler.md`](bilgiler.md) içindedir.

## Belgeler

- [KURULUM.md](KURULUM.md) / [INSTALL.md](INSTALL.md): kurulum, seçenekler, güncelleme, sorun giderme
- [CONTRIBUTING.md](CONTRIBUTING.md): derleme, test ve katkı
- [SECURITY.md](SECURITY.md): güvenlik açığı bildirme
- [bilgiler.md](bilgiler.md): mimari, kurallar ve kararlar
- [Forum](https://www.cpalius.com/tr/forums/forum/acpalius): sorular ve tartışma

## Katkı

Sorunlar, fikirler ve çekme istekleri memnuniyetle karşılanır. Önce [CONTRIBUTING.md](CONTRIBUTING.md) dosyasını okuyun. ACpalius işinize yarıyorsa bir yıldız, başkalarının onu bulmasına yardım eder.

## Lisans

[MIT](LICENSE). Tüm kod ve şablonlar sıfırdan yazılmıştır.
