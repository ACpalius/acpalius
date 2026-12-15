# Changelog · Değişiklik günlüğü

All notable changes. English first, Türkçe below each entry.

## [1.0.1] - 2026-12-16

### Changed · Değişenler

- **The panel is reachable at `http://SERVER-IP:8870` right after installation**, with the generated administrator; no SSH tunnel needed. With a domain it still moves behind HTTPS on loopback. / **Panel kurulumdan hemen sonra `http://SUNUCU-IP:8870` adresinde açılır**, üretilen yöneticiyle; SSH tüneli gerekmez. Alan adı verilince yine HTTPS'in arkasında, loopback'te çalışır.
- The firewall keeps the panel port open while the panel has no domain. / Güvenlik duvarı, panelin alan adı yokken panel portunu açık tutar.
- The installer waits for the package lock a fresh server holds at first boot. / Kurulum, yeni sunucunun ilk açılışta tuttuğu paket kilidini bekler.

## [1.0.0] - 2026-12-15

The first release. İlk sürüm.

### Added · Eklenenler

- **Sites:** Generic PHP, Laravel and Symfony sites, each in its own systemd cage (own user, own PHP-FPM, cgroup v2 limits, SFTP chroot with SSH keys only). / Her biri kendi systemd kafesinde (kendi kullanıcısı, kendi PHP-FPM'i, cgroup v2 limitleri, yalnızca SSH anahtarlı SFTP chroot) Generic PHP, Laravel ve Symfony siteleri.
- **Web server:** atomic OpenResty vhosts with `openresty -t` before every swap, hardened Laravel and Symfony rules, symlink protection. / Her değişimden önce `openresty -t` çalıştıran atomik OpenResty vhost'ları, sertleştirilmiş Laravel ve Symfony kuralları, symlink koruması.
- **SSL/TLS:** Let's Encrypt (HTTP-01, DNS-01, wildcard, renewal), Cloudflare Origin CA, own certificate, force HTTPS, Let's Encrypt for the panel domain. / Let's Encrypt (HTTP-01, DNS-01, joker, yenileme), Cloudflare Origin CA, kendi sertifikanız, HTTPS'e zorlama, panel alan adı için Let's Encrypt.
- **Cloudflare:** DNS records, encryption mode, Origin certificates and Email Routing, always with the acting user's own token and limited to the site's zone. / DNS kayıtları, şifreleme modu, Origin sertifikaları ve Email Routing; her zaman işlemi yapanın kendi token'ıyla ve sitenin bölgesiyle sınırlı.
- **Cron jobs** as systemd timers (typed tasks, no shell) and a read-only **log viewer**. / systemd zamanlayıcısı olarak **cron görevleri** (tipli, shell yok) ve salt okunur **günlük görüntüleyici**.
- **Databases and cache:** MariaDB, PostgreSQL, per-site Redis, optional Varnish. / MariaDB, PostgreSQL, site başına Redis, isteğe bağlı Varnish.
- **Admin Area:** services, firewall (nftables), CrowdSec, PHP and database settings, performance profiles, notifications, disk watchdog. / Servisler, güvenlik duvarı (nftables), CrowdSec, PHP ve veritabanı ayarları, performans profilleri, bildirimler, disk bekçisi.
- **Accounts:** Admin and Site Manager roles, Argon2id, optional TOTP, API keys, audit log. / Admin ve Site Manager rolleri, Argon2id, isteğe bağlı TOTP, API anahtarları, denetim kaydı.
- **CLI:** `acpalius-cli health`, `rebuild-all`, `create-admin`, `reset-2fa`; the daemon accepts a rebuild only from root (`SO_PEERCRED`). / `health`, `rebuild-all`, `create-admin`, `reset-2fa`; daemon yeniden üretimi yalnızca root'tan kabul eder (`SO_PEERCRED`).
- **Interface:** English and Turkish, embedded fonts (Roboto, Roboto Condensed, JetBrains Mono) and assets, no CDN. / İngilizce ve Türkçe, gömülü yazı tipleri ve dosyalar, CDN yok.
- **One-command installer** for Ubuntu 24.04 that prints the panel address (`http://IP:8870`) and the generated sign-in details over SSH. / Panel adresini (`http://IP:8870`) ve üretilen giriş bilgilerini SSH üzerinden yazan Ubuntu 24.04 için **tek komutlu kurulum**.
