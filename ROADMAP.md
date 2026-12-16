# Roadmap · Yol haritası

**English** first, **Türkçe** below. Dates are not promised; the order is.

## English

ACpalius has two goals: **the safest defaults** and **the least overhead**, behind a panel that someone who has never run a server can use.

### Done

- Every site in its own systemd sandbox with cgroup limits; an unprivileged web panel in front of a typed root daemon
- Signed releases for amd64 and arm64, update from the panel, automatic rollback
- `acpalius-cli doctor` and `repair`
- Per-site hardening, admin-only backup schedule, firewall changes that undo themselves unless confirmed

### Next: what people use every day

- One-click sign-in to a WordPress site's admin
- Full-page FastCGI cache with one-click purge
- Staging copy of a site
- Change a site's domain, `www` redirect, extra domains, maintenance page
- Database backup before a WordPress update; real cron for WP-Cron

### Then: moving in

- Import from an existing CloudPanel server (read only; the old server keeps running until DNS is switched)

### Later: deeper security

- Outgoing firewall per site, watch first, enforce later
- Passkeys and recovery codes
- Ask for the password again before dangerous actions
- Export and rotate the server's secret key
- File integrity monitoring

### Later: for automation

- OpenAPI description, with a test that the API can do what the interface does
- Provisioning endpoints for billing systems
- Prometheus metrics

### Not planned

A mail server, DNS hosting, Docker applications, Node.js and Python sites, shell access for site users, raw configuration file editors. Fewer parts means less to attack.

Want something, or want to build it? [Open an issue](https://github.com/ACpalius/acpalius/issues/new/choose).

## Türkçe

ACpalius'un iki hedefi var: **en güvenli varsayılanlar** ve **en az yük**; bunları hiç sunucu yönetmemiş birinin de kullanabileceği bir panelle.

### Yapıldı

- Her site kendi systemd kafesinde ve cgroup sınırlarıyla; tipli istekler alan root daemon'un önünde yetkisiz web paneli
- amd64 ve arm64 için imzalı sürümler, panelden güncelleme, otomatik geri alma
- `acpalius-cli doctor` ve `repair`
- Site başına sıkılaştırma, yalnızca yöneticinin ayarladığı otomatik yedek, onaylanmazsa geri dönen güvenlik duvarı değişiklikleri

### Sırada: her gün kullanılanlar

- WordPress yönetimine tek tıkla giriş
- Tek tıkla temizlenen FastCGI sayfa önbelleği
- Sitenin staging kopyası
- Alan adı değiştirme, `www` yönlendirmesi, ek alan adları, bakım sayfası
- WordPress güncellemesinden önce veritabanı yedeği; WP-Cron yerine gerçek cron

### Sonra: taşınma

- Mevcut bir CloudPanel sunucusundan içe aktarma (yalnızca okur; eski sunucu DNS geçişine kadar çalışır)

### Daha sonra: daha derin güvenlik

- Site başına çıkış güvenlik duvarı, önce gözlem sonra zorlama
- Passkey ve kurtarma kodları
- Tehlikeli işlemlerden önce parolayı yeniden sorma
- Sunucu gizli anahtarını dışa aktarma ve döndürme
- Dosya bütünlüğü izleme

### Daha sonra: otomasyon

- OpenAPI tanımı ve arayüzde yapılanın API'de de yapılabildiğini denetleyen test
- Faturalama sistemleri için hesap açma uçları
- Prometheus ölçümleri

### Planda yok

E-posta sunucusu, DNS barındırma, Docker uygulamaları, Node.js ve Python siteleri, site kullanıcılarına kabuk, ham yapılandırma dosyası düzenleyicisi. Parça azaldıkça saldırı yüzeyi de azalır.

Bir şey mi istiyorsunuz, ya da kendiniz mi yapacaksınız? [Konu açın](https://github.com/ACpalius/acpalius/issues/new/choose).
