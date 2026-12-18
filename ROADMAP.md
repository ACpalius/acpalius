# Roadmap · Yol haritası

**English** first, **Türkçe** below. Dates are not promised; the order is.

## English

ACpalius has two goals: **the safest defaults** and **the least overhead**, behind a panel that someone who has never run a server can use.

### Done

- Every site in its own systemd sandbox with cgroup limits; an unprivileged web panel in front of a typed root daemon
- Releases for amd64 and arm64 (signing is ready, not switched on yet), update from the panel, automatic rollback
- `acpalius-cli doctor` and `repair`
- Per-site hardening, admin-only backup schedule, firewall changes that undo themselves unless confirmed

### Done in 1.1

- WordPress one-click sign-in, real cron, full-page cache, site copy for staging or a new domain, `www` redirect, extra domains, maintenance page
- Outgoing connection rules, passkeys and recovery codes, a second look at the password, secret key export, integrity watch, confined backups
- OpenAPI with a parity test, suspend/resume and sign-on for billing systems, Prometheus metrics, ntfy

### In progress: 1.3

- Update progress in the panel, a DNS and certificate check for the panel's address, HTTPS before a domain, a sandboxed malware scan
- Joomla, Drupal, Laravel and Symfony on an empty site, ready to use

### Next

- SMF, MyBB and ProcessWire (they only ship a web wizard today)
- Importers for cPanel, Plesk and DirectAdmin ([CloudPanel is in](docs/MIGRATE.md))
- Database backup before a WordPress update
- Outgoing rules by destination

### Not planned

A mail server, DNS hosting, Docker applications, Node.js and Python sites, shell access for site users, raw configuration file editors. Fewer parts means less to attack.

Want something, or want to build it? [Open an issue](https://github.com/ACpalius/acpalius/issues/new/choose).

## Türkçe

ACpalius'un iki hedefi var: **en güvenli varsayılanlar** ve **en az yük**; bunları hiç sunucu yönetmemiş birinin de kullanabileceği bir panelle.

### Yapıldı

- Her site kendi systemd kafesinde ve cgroup sınırlarıyla; tipli istekler alan root daemon'un önünde yetkisiz web paneli
- amd64 ve arm64 için sürümler (imzalama hazır, henüz açılmadı), panelden güncelleme, otomatik geri alma
- `acpalius-cli doctor` ve `repair`
- Site başına sıkılaştırma, yalnızca yöneticinin ayarladığı otomatik yedek, onaylanmazsa geri dönen güvenlik duvarı değişiklikleri

### 1.1 ile yapıldı

- WordPress'e tek tıkla giriş, gerçek cron, tam sayfa önbelleği, staging ya da yeni alan adı için site kopyalama, `www` yönlendirmesi, ek alan adları, bakım sayfası
- Dışarı giden bağlantı kuralları, passkey ve kurtarma kodları, parolayı yeniden sorma, gizli anahtarı dışa aktarma, bütünlük izleme, kısıtlı çalışan yedekleme
- Parite testli OpenAPI, faturalama için askıya alma ve tek tıkla giriş, Prometheus, ntfy

### Sürüyor: 1.3

- Panelde güncelleme ilerlemesi, panel adresi için DNS ve sertifika denetimi, alan adı yokken HTTPS, kum havuzunda zararlı yazılım taraması
- Boş siteye kullanıma hazır Joomla, Drupal, Laravel ve Symfony

### Sırada

- SMF, MyBB ve ProcessWire (bugün yalnızca web sihirbazıyla geliyorlar)
- cPanel, Plesk ve DirectAdmin'den içe aktarma ([CloudPanel hazır](docs/MIGRATE.md))
- WordPress güncellemesinden önce veritabanı yedeği
- Hedefe göre çıkış kuralları

### Planda yok

E-posta sunucusu, DNS barındırma, Docker uygulamaları, Node.js ve Python siteleri, site kullanıcılarına kabuk, ham yapılandırma dosyası düzenleyicisi. Parça azaldıkça saldırı yüzeyi de azalır.

Bir şey mi istiyorsunuz, ya da kendiniz mi yapacaksınız? [Konu açın](https://github.com/ACpalius/acpalius/issues/new/choose).
