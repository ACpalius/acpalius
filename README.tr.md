<div align="center">

<img src="assets/logo.png" alt="ACpalius" width="320">

# ACpalius

**Güvenlik ve maksimum performans için Rust ile yazılmış, açık kaynaklı web barındırma kontrol paneli.**
Her site kendi kafesinde. OpenResty, PHP 8.3/8.4, WordPress, Let's Encrypt, Cloudflare, veritabanları, FTP ve SFTP tek küçük panelden yönetilir. Sunucuda Docker yok, Node.js yok, CDN yok.

[![CI](https://github.com/ACpalius/acpalius/actions/workflows/ci.yml/badge.svg)](https://github.com/ACpalius/acpalius/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-C70E2D.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/ACpalius/acpalius?color=C70E2D)](https://github.com/ACpalius/acpalius/releases)
[![Rust](https://img.shields.io/badge/rust-2024-orange.svg)](Cargo.toml)
[![Ubuntu 24.04](https://img.shields.io/badge/Ubuntu-24.04%20LTS-E95420.svg)](#seçenekler-ve-güncelleme)

[English](README.md) · **Türkçe** · [Kurulum](#seçenekler-ve-güncelleme) · [Forum](https://a.cpalius.com/forum) ve [Dokümantasyon](https://a.cpalius.com/docs/) · [Değişiklik günlüğü](CHANGELOG.md)

</div>

---

## Tek komutla kurulum

**Boş bir Ubuntu 24.04** sunucuda, root olarak:

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash
```

Bitince (imzalı, derlenmiş sürüm indirilir; sunucunuzda derleme yapılmaz) kurulum betiği aynı SSH oturumunda panel adresini yazar:

```text
https://SUNUCU-IP:8870
```

Adresi tarayıcıya yapıştırın. Panele alan adı verilene kadar kendi sertifikasını kullanır, tarayıcı bir kez uyarır. İlk sayfada **yöneticinin kullanıcı adını ve parolasını kendiniz seçersiniz**; hesap oluşunca bu sayfa kalıcı olarak kapanır. Yazılan adres tek kullanımlık bir token taşır, sayfayı sizden önce başkası alamaz. Tünel yok, kopyalanacak üretilmiş parola yok. Sonra panele HTTPS'li bir alan adı verin (*Admin Area → Settings → Panel Access*, tek düğme, Let's Encrypt dahil). Seçenekler ve güncelleme aşağıda.

## Seçenekler ve güncelleme

```bash
sudo ./install-server.sh --minimal        # yalnızca MariaDB ve Redis (CrowdSec yok)
sudo ./install-server.sh --php 8.4        # yeni sitelerin varsayılan PHP sürümü
sudo ./install-server.sh --admin alice    # bu yöneticiyi oluşturur, üretilen parolayı yazar
sudo ./install-server.sh --with-postgresql --with-varnish   # ya da sonra panelden ekleyin
sudo ./install-server.sh --help
```

Tek satırlık komutta seçenekleri `| sudo bash -s --` sonrasına ekleyin. Güncellemek için `sudo acpalius-cli update` çalıştırın veya panelde *Araçlar → Güncelleme* sayfasını kullanın; siteler ve veriler korunur. Kurulum programı bir şeyi değiştirmeden önce çalışan programları ve panel veritabanını kopyalar; yeni sürüm açılmazsa bunları kendiliğinden geri koyar ([runbook](docs/RUNBOOK.md)).

Bir şey ters giderse: `acpalius-cli health`, `acpalius-cli doctor`, `acpalius-cli reset-password KULLANICI`, `acpalius-cli setup-token` (ilk kurulum adresi kaybolduysa) ve `journalctl -u acpalius-daemon -u acpalius-web -e`. Kurulum günlüğü `/var/log/acpalius-install.log` dosyasındadır. Site başına disk sınırı için `/home` `usrquota` ile bağlanmalıdır.


## Ekran görüntüleri

![Gösterge paneli](docs/screenshots/dashboard.png)

| Siteler | Servisler |
|---|---|
| ![Siteler](docs/screenshots/sites.png) | ![Servisler](docs/screenshots/instance.png) |

![Giriş](docs/screenshots/login.png)

## Neden ACpalius

Ortak PHP barındırma panelleri genelde tüm siteleri tek havuzda, tek kullanıcıyla ve yetkili büyük bir web uygulamasının arkasında çalıştırır. ACpalius bunun tersini yapar:

- **Her site bir kafestir.** Kendi Linux kullanıcısı, kendi PHP-FPM servisi, cgroup v2 sınırlarıyla (`MemoryMax`, `CPUQuota`, `TasksMax`) kendi systemd korumalı alanı, `ProtectSystem=strict`, `NoNewPrivileges`, sistem çağrısı süzgeci ve özel `/tmp`. İsteğe bağlı olarak Unix soketli kendi Redis'i; önbellek ve oturumlar için ayrı iki soket. Siteler birbirini göremez ve panele erişemez.
- **Web paneli yetkisizdir.** `acpalius-web` yetkisiz bir kullanıcıyla çalışır. Sisteme dokunan her şeyi `acpalius-daemon` (root) yapar; daemon yalnızca Unix soketi üzerinden gelen *tipli* istekleri kabul eder, arayanın kim olduğunu denetler (`SO_PEERCRED`) ve her değeri yeniden doğrular.
- **Asla shell yok.** Alt süreçler argüman dizisiyle başlar. Kullanıcı girdisi hiçbir zaman `sh -c`'ye ulaşmaz.
- **Atomik yapılandırma.** Vhost, PHP-FPM havuzu, systemd unit ve veritabanı ayarları geçici dosyaya yazılır, `fsync` edilir, sözdizimi sınanır (`openresty -t`, `php-fpm -t`), sonra `rename` ile yerine alınır. Sınama başarısızsa önceki sürüm yayında kalır.
- **Tek doğruluk kaynağı.** Her şey `/var/lib/acpalius/state.db` içindedir (SQLite, WAL). Sunucudaki her dosya ondan yeniden üretilebilir: `acpalius-cli rebuild-all`.
- **Tek ikili dosya, CDN yok.** Arayüz (HTMX, Alpine, uPlot, CodeMirror, yazı tipleri) `rust-embed` ile gömülüdür. Çevrimdışı çalışır, üçüncü bir taraftan hiçbir şey yüklenmez.
- **Bilerek küçük.** E-posta sunucusu, DNS sunucusu, sürekli çalışan antivirüs servisi, konteyner yok. DNS Cloudflare API'siyle yapılır, güvenlik duvarı nftables ve CrowdSec'tir. Daha az parça, daha az saldırı yüzeyi ve bakım demektir.

## Çekirdek asla ölmez

Bir sunucu paneli en çok bir şeyler bozulduğu gün önemlidir.

- **Bekçi.** Düşen servisler yeniden başlatılır; disk dolmadan izlenir ve temizlenir; panel ve daemon bellek bitince öldürülecekler arasında en sondadır.
- **Her şey yeniden üretilebilir.** `acpalius-cli doctor`, `repair` ve `rebuild-all` üretilen her dosyayı tek veritabanından yeniden yazar.
- **Kendini geri alan güncellemeler.** İmzalı ve sağlama toplamlı sürümler; yeni sürüm açılmazsa eskisi ve veritabanı geri gelir.
- **Sizi dışarıda bırakmayan değişiklikler.** Güvenlik duvarı değişikliği onaylanmazsa kendiliğinden geri döner; yöneticinin adresi asla engellenmez.

## Ayarlamak zorunda olmadığınız güvenlik

Passkey, TOTP ve kurtarma kodları · Argon2id · tehlikeli değişikliklerden önce yeniden parola · her site kendi kullanıcısıyla systemd kafesinde · site başına çıkış bağlantısı kuralı · root yetkisini belirleyen dosyaların izlenmesi · Landlock ile kısıtlı yedekleme · CrowdSec ve nftables · sırlar diskte şifreli.

## Özellikler

| Alan | Neler var |
|---|---|
| **Site gösterge paneli** | Bir siteyi açınca gösterge paneli gelir: site bilgileri, canlı işlemci ve bellek grafikleri, bu ayki trafik, disk kullanımı, veritabanı boyutları ve kısayollar |
| **Site türleri** | Generic PHP, Laravel, Symfony, CPalius, WHMCS, OpenCart, **WordPress** (WP-CLI ile kurulum kartı: başlık, yönetici, e-posta, çoklu site), **statik HTML** ve **ters vekil**; her birinin kendi OpenResty şablonu var ([templates/openresty](templates/openresty/README.md); Drupal, Joomla ve diğer CMS'ler için yeniden kullanılabilir). **PHP 7.0 – 8.5**: bir sürümü panelden kurar, açıp kapatır veya kaldırırsınız (her sürüm ionCube Loader ile gelir, siz açana kadar kapalıdır; modüller tek tek açılıp kapatılır). Siteye özel kaynak sınırları, askıya alma, devam ettirme, proje klasörü korumalı silme |
| **Web sunucusu** | Derleme zamanında denetlenen şablonlardan OpenResty vhost'ları, sertleştirilmiş Laravel ve Symfony konumları (`.env`, `.git`, `composer.*` kapalı), symlink koruması, HTTP Basic Auth, IP izin ve engel listeleri, **"yalnızca Cloudflare trafiği" kipi**, yöneticiler için vhost düzenleyici (izin listesiyle denetlenir) |
| **SSL/TLS** | Let's Encrypt (HTTP-01, DNS-01, joker, otomatik yenileme), Cloudflare Origin CA, kendi sertifikanız, HTTPS'e zorlama ve **panelin kendi alan adı için tek düğmeyle sertifika** |
| **Cloudflare** | Kullanıcıya özel API token: DNS kayıtları, şifreleme kipi, Origin sertifikaları. Token yalnızca işlem yaptığınız sitenin bölgesine dokunur |
| **Dosya ve erişim** | Kod düzenleyicili ve sağ tık menülü dosya yöneticisi; yalnızca SSH anahtarlı **SFTP** (`internal-sftp` + chroot, parola yok, shell yok); Pure-FTPd ile **düz FTP**, TLS zorunlu, sanal kullanıcılar, her biri sizin seçtiğiniz bir klasörle sınırlı |
| **Veritabanları** | MariaDB ve PostgreSQL, adıyla yönetilen veritabanı kullanıcıları, her birinin kendi parolası ve okuma/yazma ya da salt okunur yetkisi (ek kullanıcı MariaDB'de); **Adminer veya phpMyAdmin'e tek tıkla giriş**, parola yazmadan; siteye özel Redis ve Varnish |
| **Yedekleme** | **Yerel**, **Amazon S3** ve **Cloudflare R2**, siteye bir ilke: günlük, haftalık veya aylık; her şey, yalnızca dosyalar veya yalnızca veritabanları; sunucu sakinken çalışması için saat aralığı; en yeni N yedek tutulur, eskiler silinir. Elle yedek alın, **indirin** veya **tek tıkla geri yükleyin** (önce bir güvenlik kopyası alınır). Artımlı ve tekilleştirilmiş (restic) |
| **Zararlı yazılım taraması** | **Linux Malware Detect**: her dosyayı, yalnızca son günlerde değişenleri veya tek bir klasörü tarar. Yöneticiler tüm siteler için gece taraması kurar; site kullanıcıları kendi sitelerini elle tarar. Yalnızca rapor verir, hiçbir şey taşınmaz veya silinmez |
| **Otomasyon** | systemd zamanlayıcısı olarak tipli **cron görevleri** (PHP betiği, Laravel `schedule:run`, Symfony console), şimdi çalıştır ve son çıkış kodu; salt okunur **günlük görüntüleyici** (OpenResty ve PHP: son satırlar, süzgeç, indirme) |
| **Sunucu** | cgroup'lardan canlı işlemci, bellek, disk ve süreç görünümü, servis denetimi, nftables güvenlik duvarı, CrowdSec engelleri, performans profilleri, disk bekçisi (%85 uyarı, %92 acil temizlik), bildirimler (Telegram, Discord, webhook, SMTP) |
| **Yalıtım ve sağlık** | Hesap bütçeli sınır profilleri (hosting paketleri); sunucu sağlığı sayfası, düzeltmeli kurulum puanı; temizlik; panel, servis ve işletim sistemi güncellemeleri |
| **Önbellek** | Siteye özel Redis ve Memcached (Memcached varsayılan açık), sayfa önbelleği, statik HTML önbellek, Varnish |
| **Sunucu taşıma** | CloudPanel, cPanel, Plesk (son ikisi gerçek sunucuda denenmedi) ya da FTP'den; dosyalar, veritabanları ve canlı günlükle ([rehber](docs/MIGRATE.md)) |
| **Kişiler** | Admin ve Site Manager rolleri, **izinli özel roller** (örneğin her siteyi görebilen ama değiştiremeyen bir personel rolü), Argon2id parolalar, isteğe bağlı TOTP iki adımlı giriş, IP izin listeli API anahtarları, denetim kaydı |
| **Arayüz** | Elle yazılmış CSS, Türkçe ve İngilizce, yazdıkça her sayfayı, ayarı ve yardım cümlesini bulan **derin arama** |
| **Günlük işler** | Gerçek cron ile WordPress'e tek tıkla giriş, tek tıkla temizlenen **tam sayfa önbelleği**, staging ya da yeni alan adı için **site kopyalama**, `www` yönlendirmesi, ek alan adları, bakım sayfası, askıya alma |
| **Faturalama ve izleme** | OpenAPI tanımlı REST API; faturalama sistemleri için askıya alma, devam ettirme, limit ve **tek tıkla giriş**; Prometheus ölçümleri; ntfy, Telegram, Discord, webhook ve SMTP bildirimleri; müşteri olarak giriş ve tek kullanımlık destek bağlantısı (ikisi de kayda geçer) |
| **Kurtarma** | `acpalius-cli update` (yerinde güncelleme), `health`, `rebuild-all`, `create-admin`, `reset-2fa`; panel adresini ve sunucu bilgilerini gösteren giriş afişi |

## Mimari

```text
 Tarayıcı ──HTTP(S)──▶ acpalius-web  (yetkisiz, Axum + HTMX arayüz + REST API)
                            │  tipli IPC, Unix soketi /run/acpalius/daemon.sock
                            ▼
                      acpalius-daemon (root)  ──▶ systemd · OpenResty · PHP-FPM · MariaDB · PostgreSQL
                            │                      Redis · Varnish · Pure-FTPd · nftables · CrowdSec
                            │                      Cloudflare API · Let's Encrypt
                            ▼
                  /var/lib/acpalius/state.db  (SQLite WAL, tek doğruluk kaynağı)
```

Dört crate: `acpalius-core` (modeller, doğrulayıcılar, IPC tipleri, SQLite katmanı), `acpalius-web`, `acpalius-daemon` ve `acpalius-cli`.

Alan adı verene kadar panel 8870 portunu dinler; böylece yeni bir sunucuya hemen girilebilir (kendi sertifikasıyla HTTPS, tarayıcı bir kez uyarır; alan adını bir an önce verin). Alan adı verilince OpenResty ve TLS'in arkasına geçer, yalnızca loopback'i dinler ve 8870 kapanır. Veritabanı yöneticisi (Adminer veya phpMyAdmin) bir yönetici açana kadar kapalıdır ve 30 dakika hiç ziyaret edilmezse kendiliğinden kapanır. Sitelerinize erişimi olmayan ayrı bir servistir ve yalnızca HTTPS üzerinden, giriş yapmış yöneticilere açıktır. Panelden bir veritabanını açmak tek kullanımlık bağlantıyla girer.

## Gereksinimler

- Ubuntu 24.04 LTS, amd64 veya arm64, **boş** (çalışan nginx veya Apache olmamalı)
- root erişimi, 2 GB bellek önerilir, 6 GB boş disk
- Sunucudan internet erişimi
- Sağlayıcınızın ağ güvenlik duvarı varsa TCP 8870 (panel), 80 ve 443 (siteler) açın. İsteğe bağlı: 8871 (veritabanı yöneticisi), 21 ve 40000-40049 (FTP)

## Durum

ACpalius gençtir. Kod 800'den fazla otomatik testle kapsanır, ana akışlar Ubuntu 24.04'te duman testinden geçti. Üçüncü taraflara bağlı parçalar (Let's Encrypt, S3 ve R2 yedekleri, Linux Malware Detect, ek PHP sürümü kurma, FTP istemcileri, kotalı gerçek diskler) gerçek sunucularda az kullanıldı. **Önce bir deneme sunucusunda deneyin**; sizi şaşırtan her şey için [sorun açın](https://github.com/ACpalius/acpalius/issues/new/choose). Her sürüm [değişiklik günlüğünde](CHANGELOG.md) listelenir.

Bilerek kapsam dışı: Node.js ve Python siteleri, Docker, e-posta sunucusu, DNS barındırma, site kullanıcılarına shell erişimi.

## Belgeler

- [Kullanım kılavuzu](https://github.com/ACpalius/acpalius/wiki/Ana-Sayfa) ([docs/wiki](docs/wiki) içinde de): her sayfa ve ayar
- [docs/MIGRATE.md](docs/MIGRATE.md): başka bir panelden site taşıma
- [docs/RUNBOOK.md](docs/RUNBOOK.md): bir şeyler ters gittiğinde ne yapılır
- [docs/DECISIONS.md](docs/DECISIONS.md) ve [docs/KNOWN_ISSUES.md](docs/KNOWN_ISSUES.md): neden böyle ve neler yok
- [templates/openresty/README.md](templates/openresty/README.md): site şablonları ve CMS eklemek
- [CONTRIBUTING.md](CONTRIBUTING.md): derleme, test ve katkı
- [SECURITY.md](SECURITY.md): güvenlik açığı bildirimi
- [CHANGELOG.md](CHANGELOG.md): her sürümde ne değişti
- [Forum](https://a.cpalius.com/forum) ve [Dokümantasyon](https://a.cpalius.com/docs/): sorular ve tartışma

## Katkı

Sorunlar, fikirler ve çekme istekleri memnuniyetle karşılanır. Önce [CONTRIBUTING.md](CONTRIBUTING.md) dosyasını okuyun. ACpalius işinize yaradıysa bir yıldız, başkalarının onu bulmasına yardım eder.

## Lisans

[MIT](LICENSE). Tüm kod ve şablonlar sıfırdan yazılmıştır.
