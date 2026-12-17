# ACpalius: geliştirici bilgileri

<img src="assets/logo.png" alt="ACpalius" width="420">

ACpalius, Rust ile yazılan bir sunucu yönetim (hosting) panelidir. Her siteyi kendi Linux kullanıcısı, kendi PHP-FPM servisi ve systemd kafesi içinde, diğer sitelerden yalıtılmış olarak çalıştırır. Konteyner kullanmaz. Hedef platform Ubuntu 24.04'tür.

Lisans MIT'dir. Depo, proje tamamlanana kadar kapalı (private) kalacaktır; `LICENSE` dosyası açılmadan önce eklenecektir.

## Durum

| Faz | Kapsam | Durum |
|-----|--------|-------|
| 1 | Çekirdek ve kafes | Tamamlandı; Ubuntu 24.04'te uçtan uca denendi |
| 2 | Web paneli ve site yönetimi | Tamamlandı; Ubuntu 24.04'te (WSL) uçtan uca denendi |
| 3 | MariaDB / PostgreSQL ve site başına Redis | Tamamlandı; Ubuntu 24.04'te uçtan uca denendi |
| 3.5 | Üst menü, site yönetim alanı, Admin Area, dosya yöneticisi | Tamamlandı; Ubuntu 24.04'te (WSL) uçtan uca denendi |
| 3.6 | Dashboard, roller, Admin Area, Varnish, Basic Auth ve IP kuralları | Kod tamam; Ubuntu 24.04'te (WSL) `access-` ve `admin-smoke-test.sh` ile denendi |
| 4 | Cloudflare DNS, DNS-01 SSL, Email Routing | Tamamlandı (Aşama 6 ve 7.2); gerçek Cloudflare ile denenmedi |
| 5+ | Yedekleme, izleme, imzalı sürümler, WordPress araçları, CloudPanel'den taşıma | Tamamlandı (v1.0.8 – v1.2.1); Git deploy ve queue/scheduler planlanmadı |
| 1.3 | Güncelleme ilerlemesi, panel adresi denetimi, sertleştirme, uygulama mağazası | Kod tamam; gerçek sunucuda denenmedi |

**Faz 2 kapsamı**

- `acpalius-web`: Argon2id ile giriş, isteğe bağlı TOTP 2FA (panelden QR ile açılır), hız sınırı, API anahtarları (okuma/yazma yetkisi ve IP listesi).
- Panelden ve API'den site oluşturma, listeleme, silme; SFTP SSH anahtarı ekleme ve silme.
- Binary içine gömülü saf CSS + HTMX + Alpine arayüzü (CSS framework yok); Türkçe ve İngilizce. Sunucuda Node.js gerekmez.
- `acpalius-cli create-admin` ve `reset-2fa`.
- Panel, alan adı verilene kadar `0.0.0.0:8870` üzerinde kendinden imzalı sertifikayla HTTPS sunar (kurulumdan sonra `https://IP:8870` ile girilir; düz HTTP istekleri HTTPS'e yönlendirilir); alan adı verilince `127.0.0.1` üzerinde OpenResty/TLS'nin arkasına geçer.

**Faz 3 kapsamı**

- Motorlar isteğe bağlıdır: `dev-setup-ubuntu.sh --with-mariadb --with-postgresql --with-redis`. İstenmeyen motor kurulmaz; panel yalnızca kurulu olanları gösterir (web süreci başlarken algılar, sonradan kurulan motor için yeniden başlatılır).
- Veritabanı adı ve kullanıcı adı aynıdır: `s<siteid>_<ad>`. Kullanıcı yalnızca kendi veritabanına erişir.
- Parola düz metin saklanmaz: panel üretir, bir kez gösterir. `state.db` yalnızca motorun kendi doğrulayıcısını tutar (MariaDB özeti, PostgreSQL SCRAM), bu yüzden kullanıcılar veritabanından yeniden kurulabilir.
- Redis: her siteye kendi servisi (`acpalius-redis-<site_user>`), kendi kullanıcısı ve `0700` Unix soketi; TCP kapalı. `maxmemory` (16–4096 MB, varsayılan 64) ve buna bağlı cgroup sınırı (`maxmemory * 1,5 + 32` MB). `CONFIG`, `DEBUG`, `MODULE` kapalıdır; diske yazılmaz.
- Uygulamalar MariaDB'ye `localhost` (soket), PostgreSQL'e `127.0.0.1:5432` üzerinden bağlanır.

**Faz 3.5 kapsamı**

- Üst menü: Dashboard ve Sites; sağda Admin Area ve kullanıcı menüsü.
- Site alanı: üstte domain, site kullanıcısı ve IP; altında Settings, Vhost, Databases, Cache (Redis), SSL/TLS, Security, SSH/FTP, File Manager, Cron Jobs, Logs. Cron Jobs ve Logs Aşama 7.1 ile dolduruldu (aşağıya bakın); Security sekmesi site sayfasında çalışır.
- Settings: web root alt dizini, SSH anahtarları, site başına PHP sürümü ve limitleri, ek PHP direktifleri, Redis (aç/kapat, bellek, boşalt), site silme.
- Vhost: OpenResty config'ini görüntüleme ve izin listesiyle sınırlı düzenleme; panelin ürettiğine geri dönme.
- File Manager: klasör ağacı, oluşturma, yeniden adlandırma, silme, sürükle-bırak yükleme, indirme, `.zip`/`.tar.gz`, chmod, CodeMirror editörü (2 MB'a kadar UTF-8 dosyalar).

**Faz 3.6 kapsamı**

- Dashboard salt okunurdur: sistem özeti ve altı grafik (CPU, bellek/swap, disk, ağ, yük, en çok kaynak kullanan siteler; 15 dk – 24 sa). Yönetim düğmesi ve süreç tablosu yoktur. Ölçümleri daemon 5 saniyede bir `/proc` ve cgroup v2'den okur, 24 saati bellekte tutar (daemon yeniden başlayınca geçmiş sıfırlanır). Harici ajan ve grafik kütüphanesi yoktur.
- Roller: **Yönetici** her şeye erişir. **Site yöneticisi** yalnızca atanan siteleri görür; Admin Area, Dashboard, vhost sekmesi ve site silme kapalıdır (adresle denense de 403). Kendi hesabına atanmış azami sayıya kadar site açabilir; kaynak limitleri standarttır (512 MB, %100 CPU, 10 GB, 100 GB aktarım). İzin listesi `auth/session.rs` içindedir; listede olmayan her yeni sayfa onlara kapalıdır.
- Yeni siteler `/home/<site_user>/htdocs/<domain>/` altından yayınlanır (Laravel/Symfony: onun `public` dizini) ve bir karşılama sayfasıyla açılır. Eski `/srv/sites` yapısındaki siteler taşınmaz: silinip yeniden oluşturulmalıdır (dosyaları diskte bırakılır).
- Admin Area (`/admin/…`), sol menülü ve üstte sunucu bandı:
  - **Instance:** servisler (durum, PID, RAM, çalışma süresi; başlat/durdur/yeniden başlat/yenile) ve `/proc` süreç listesi; süreç sonlandırma (`SIGTERM`, pidfd ile; PID yeniden kullanılmışsa reddedilir). Panelin kendi servislerine yalnızca yeniden başlatma uygulanır.
  - **Service Settings → PHP** (Instance içinde): kurulu her PHP sürümü için ayrı sunucu ayarları. Dağıtımın `php.ini` dosyası değişmez; doğrulanan direktifler `/etc/php/<sürüm>/fpm/conf.d/99-acpalius-custom.ini` override dosyasına atomik yazılır, tam FPM yapılandırması `php-fpm -t` ile sınanır ve yalnızca o sürümün etkin site FPM servisleri yeniden başlatılır. `state.db`'deki PHP ayarları daemon açılışında yapılandırma dosyalarına yeniden uygulanır. ZIP kurulumla gelir; ionCube yalnızca ilgili sürüm için ayrıca kuruluysa açılıp kapatılabilir. Özel override tek işlemle kaldırılarak paket varsayılanlarına dönülebilir.
  - **Service Settings → MariaDB** (yalnızca kuruluysa): en fazla bağlantı, InnoDB arabellek havuzu, en büyük paket, yavaş sorgu günlüğü ve eşiği. Boş sayı performans profilinin değerini korur. Değerler profil dosyasıyla aynı dosyaya (`99-acpalius.cnf`) yazılır; böylece iki dosya çakışmaz ve profil değişince ayarlar kaybolmaz. `mariadbd --defaults-file … --help --verbose` ile sınanır, MariaDB yeniden başlatılır, açılmazsa eski dosya geri konur. Ayarlar `state.db`'de `mariadb_settings` anahtarındadır; dosya yoksa daemon açılışında yeniden yazılır (var olan dosyaya dokunulmaz, MariaDB her açılışta yeniden başlamaz).
  - **Service Settings → PostgreSQL** (yalnızca kuruluysa): en fazla bağlantı, shared_buffers, work_mem ve yavaş sorgu eşiği (`log_min_duration_statement`). Boş sayı profilin değerini korur. Değerler her kümenin `conf.d/99-acpalius.conf` dosyasına profille birlikte yazılır, `postgres -C` ile sınanır, küme yeniden başlatılır, açılmazsa eski dosya geri konur. Ayarlar `state.db`'de `postgresql_settings` anahtarındadır; bir kümenin dosyası yoksa daemon açılışında yeniden yazılır, var olana dokunulmaz. Profil değişince ayarlar korunur.
  - **Service Settings → Redis** (yalnızca kuruluysa): Redis'i olan tüm sitelere ortak uygulanır: bellek dolunca politika (altı sabit değer), boşta zaman aşımı, en fazla istemci. Bellek sınırı sitenin kendisindedir. Ayarlar `state.db`'de `redis_settings` anahtarındadır; daemon açılışında okunur ve sitelerin Redis dosyalarını her zamanki gibi `heal` eşitler. Kaydetmek ilgili her sitenin Redis'ini yeniden başlatır (önbellek boşalır); biri açılmazsa o site kendi dosyasını geri alır, öncekiler eski ayarla yeniden yazılır. Standart ayarlar dosyaya satır eklemez, bu yüzden yükseltmede hiçbir Redis yeniden başlamaz.
  - **Service Settings → İnce ayarlar** (MariaDB, PostgreSQL, Redis, OpenResty sayfalarının altında; PHP sayfasında "İnce ayarlar" tablosu): her servis için gruplu kartlar (Bağlantılar, Bellek, Depolama, Zaman aşımları, Performans, Günlükleme, Güvenlik) ve alan başına tipli girdi (aralıklı sayı, açık/kapalı/varsayılan, izin listeli seçim). Tablolar `acpalius-core/src/tweaks.rs`'tedir (MariaDB 25, PostgreSQL 27, Redis 17, OpenResty 19 alan); tablo dışı ad, aralık dışı değer veya listede olmayan kelime kabul edilmez. Boş alan yazılmaz, servis kendi değerini kullanır. İnce ayarlar yeni IPC isteği gerektirmez: mevcut `Set…Settings` isteğinin `tweaks` alanında gider; temel form kaydedilince saklı ince ayarlar korunur. Daemon satırları servisin söz diziminde üretir (MariaDB/PG `anahtar = değer`, Redis `anahtar değer`, OpenResty `anahtar değer;` ve main/events/http bloklarına yerleştirir); mevcut sınama ve geri alma akışı aynıdır. PHP'de aynı iş `SERVER_DIRECTIVES` + `directive_input` tablosuyla yapılır; form tek yönergeyi ayarlar/temizler, diğer geçersiz kılmalar kalır.
  - **Admin → Security → Koruma düzeyi ve kurallar** (nftables adımı): Temel / Orta / Azami hazır düzeyleri ya da özel anahtarlar (ping: yanıtla/hız sınırla/düşür, SYN seli koruması, adres başına yeni SSH bağlantısı sınırı, düşürülen paketleri günlüğe yazma) ve en çok 100 satırlık kural tablosu (izin/engel, protokol, port ya da aralık, kaynak adres/ağ, dakikada yeni bağlantı sınırı, not). Her şey tipli değerdir (`acpalius-core/src/firewall_policy.rs`); web `SetFirewallPolicy` gönderir, daemon nft metnini kendisi üretir, `nft -c` ile sınar, yükler, başarılıysa `state.db`'ye (`firewall_policy`) yazar. Güvenlik duvarı kapalıyken seçim saklanır, açılınca yüklenir. Engel kuralı kaynak ister (en geniş /8 IPv4, /16 IPv6) ve her şeyden önce denetlenir; SSH, 80 ve 443 diğer herkese her zaman açık kalır. Giden trafik süzülmez (panelin Cloudflare ve güncelleme erişimi kesilmesin diye). 
  - **Admin → Security → CrowdSec ayarları**: engel süresi (1–720 saat), izlenecek kaynaklar (SSH journal'ı, sitelerin `/var/log/acpalius/site_*/` web günlükleri), izin listesinden seçilen hub koleksiyonları (linux, sshd, nginx, base-http-scenarios, http-cve, whitelist-good-actors), en çok 50 satırlık "asla engelleme" listesi (loopback her zaman eklidir) ve elle adres engelleme (1–8760 saat). Tipli değerlerdir (`acpalius-core/src/crowdsec_policy.rs`); web `SetCrowdsecSettings`/`BanAddress` gönderir, daemon `profiles.yaml`, `acquis.d/acpalius.yaml` ve `parsers/s02-enrich/acpalius-whitelist.yaml` dosyalarını kendisi üretir (atomik yazma), koleksiyonları `cscli collections install` ile kurar, `crowdsec -t` ile sınar, `systemctl try-reload-or-restart crowdsec` yapar; başarısızlıkta dosyaları geri koyar, başarılıysa `state.db`'ye (`crowdsec_settings`) yazar. İzin listesindeki bir ağ elle de engellenemez. Seçilmeyen koleksiyon kaldırılmaya çalışılır; başka koleksiyon gerektiriyorsa kalır.
  - **Service Settings → OpenResty**: varsayılan yükleme sınırı, gzip, keep-alive zaman aşımı, işçi başına bağlantı. Ana yapılandırma şablonu bu değerlerle üretilir, `openresty -t -c` ile sınanır, `reload` edilir. Ayarlar `state.db`'de `openresty_settings` anahtarındadır ve sunucu yapılandırması her uygulandığında okunur. Siteler yükleme sınırını kendi PHP ayarlarından aldığı için bu değer yalnızca sınır tanımlamayan yerlerde geçerlidir.
  - **Database Engines:** yalnızca motorlar ve donanıma göre hesaplanan `low_ram` / `balanced` / `high_traffic` profilleri. Uygulamak `99-acpalius` dosyalarını sınayıp yazar; motor kalkmazsa eski dosya geri gelir.
  - **Users:** Admin ve Site Manager hesapları (yalnızca `state.db`).
  - **Security:** nftables (`inet acpalius` tablosu; SSH, 80, 443 her zaman açık), CrowdSec engel listesi ve ban kaldırma, 2FA, API anahtarları. CrowdSec için `--with-crowdsec`; engellemenin uygulanması ayrıca bir bouncer ister.
  - **Events:** denetim kaydı (son 10.000) ve iş kuyruğu geçmişi.
  - **Settings:** hostname (`hostnamectl` + `/etc/hosts`), saat dilimi (`timedatectl`), panel portu ve genel adı (kendinden imzalı, yapıştırılan veya Let's Encrypt sertifikası; bkz. Aşama 7.2), Telegram/Discord/Webhook/SMTP bildirimleri.
- Watchdog (daemon içinde): servisleri 15 saniyede bir denetler, en fazla 3 kez yeniden başlatır ve 15 dakikalık bekleme uygular; diski 60 saniyede bir denetler (%85 uyarı, %92 üstü acil temizlik ve yedeklerin durması); `state.db`'yi saatte bir yedekler ve bozulursa geri yükler; olaylar ve bildirimler panelde görünür.
- OpenResty her zaman `systemctl reload --job-mode=ignore-dependencies openresty` ile yenilenir: daemon birimi OpenResty'den sonra sıralandığı için, daemon durdurulurken verilen düz bir reload kilitlenir ve zaman aşımında yeni config geri alınır.
- Site başına disk kotası (Linux kotası) ve aylık HTTP aktarım limiti (aşılınca ay sonuna kadar 509).
- Cache sekmesi: site başına Varnish (`--with-varnish`), önbellek dışı yollar ve temizleme. Akış: OpenResty (80) → Varnish → OpenResty, yalnızca Unix soketleriyle.
- Security sekmesi: HTTP Basic Auth kullanıcıları ve IP izin/engel listesi. Parolalar SHA-512 crypt özeti olarak saklanır (salt 16 karakter: `crypt()` fazlasını keser).

## Sürüm sonrası eklenenler (yayınlanmadı)

- Otomatik yedek zamanlaması ve yedek silme yalnızca Admin'de (`POST /admin/backups/policy/{id}`).
- Güvenlik sayfası sekmeli (`/admin/security/<sekme>`).
- PHP: üç hazır profil (`PhpPreset`, `acpalius-core/src/php.rs`), mevcut `SetPhpCustomIni` yoluyla yazılır; `disable_functions` izin listesinde (yalnızca fonksiyon adı listesi).
- Site kullanıcı numaraları 400000'den başlar ve yeniden kullanılmaz (`cage/ids.rs`).
- `/setup` tek kullanımlık token ister (`acpalius-cli setup-token`).
- `acpalius-cli doctor` yazma yapmaz; `repair --auto` güvenli onarımlar, `--all --yes` `rebuild-all`.
- Güvenlik duvarı kural/açma değişikliği 60 saniye içinde `ConfirmFirewall` ile onaylanmazsa geri alınır.
- `SiteStats { fresh }`: "şimdi ölç"; `du` düşük öncelikle, aynı anda iki tane.
- Denetim kaydı CSV: `GET /admin/events/audit.csv`.

## Mimari

```
acpalius-web (yetkisiz) ──jobs kuyruğu──> state.db (SQLite, WAL) <── acpalius-daemon (root)
          └──── Unix soketi (canlılık, dosya işlemleri, ölçümler, motorlar) ───┘
```

Panel sisteme dokunmaz: ayar değişikliğini `state.db`'ye yazar ve aynı işlemde `jobs` tablosuna bir iş ekler. Daemon kuyruğu saniyede bir okur, işi yapar ve sonucunu işe yazar.

| İş türü | Yaptığı |
|---------|---------|
| `provision_site` | Kafes, vhost ve anahtar dosyası; siteyi `active` veya `failed` yapar |
| `delete_site` | Vhost, anahtarlar, servis, dosyalar, kullanıcı, loglar ve kayıt; yarıda kalırsa yeniden denenebilir |
| `sync_ssh_keys` | `/etc/acpalius/ssh/keys/<site_user>` dosyasını veritabanından yeniden yazar |
| `sync_databases` | Sitenin veritabanlarını ve kullanıcılarını oluşturur, parolayı uygular, silinecekleri kaldırır |
| `sync_redis` | Sitenin Redis servisini kurar, günceller veya kaldırır |
| `apply_site` | Web root, PHP ayarı veya vhost değişince FPM pool'unu, unit'i ve vhost'u yeniden uygular |
| `flush_redis` | Sitenin Redis'ini, site kullanıcısı olarak `flushall` ile boşaltır |
| `purge_varnish` | Sitenin Varnish'teki sayfalarını `ban` ile düşürür |

İş yükü yalnızca `{"site_id": N}` taşır.

| Crate | Görevi |
|-------|--------|
| `acpalius-core` | Modeller, doğrulayıcılar, IPC protokolü, SQLite katmanı |
| `acpalius-daemon` | Root yetkili işlemler: vhost, kafes, veritabanı, Redis, sunucu ayarları, IPC sunucusu |
| `acpalius-web` | Web arayüzü ve REST API (yetkisiz) |
| `acpalius-cli` | Yönetici hesabı komutları (`create-admin`, `reset-2fa`) |

Diğer klasörler: `migrations/` (SQLx), `templates/` (Askama ile derleme zamanında kontrol edilen config ve sayfa şablonları), `scripts/` (kurulum ve uçtan uca testler).

### IPC protokolü

`/run/acpalius/daemon.sock` (0660, grup `acpalius`) üzerinden satır başına bir JSON nesnesi:

| İstek | Yaptığı |
|-------|---------|
| `{"op":"ping"}` | Sürüm ve canlılık kontrolü |
| `{"op":"apply_server_config"}` | OpenResty ana config'i, SFTP kuralları, bildirim unit'i |
| `{"op":"apply_cage","site_id":1}` | Kullanıcı, dizinler, FPM pool'u, systemd unit'i; servisi etkinleştirip başlatır |
| `{"op":"apply_vhost","site_id":1}` | Sitenin OpenResty vhost'u |
| `{"op":"files","site_id":1,"action":{…},"body_len":0}` | Bir dosya yöneticisi işlemi; yazmada JSON satırını dosya içeriği izler. `action.kind="log"` günlük sonunu düz metin olarak döner (aşağıya bakın) |
| `{"op":"cron_status","site_id":1}` | Sitenin zamanlanmış görevlerinin son çalışması, çıkış kodu ve sonraki çalışması (`systemctl show`) |

Kuyruğa girmeyen, hemen yanıtlanan istekler: okuma (`system_info`, `metrics`, `processes`, `services`, `firewall_status`, `crowdsec_status`, `php_configuration`) ve Admin Area işlemleri (`control_service`, `signal_process`, `apply_db_profile`, `set_php_custom_ini`, `set_php_extension`, `set_hostname`, `set_timezone`, `manage_firewall`, `set_firewall_policy`, `set_crowdsec_settings`, `ban_address`, `unban`, `set_panel_access`, `dns_list`, `dns_save`, `dns_delete`, `dns_proxy` (DNS, aşağıya bakın), `email_list`, `email_set_routing`, `email_rule_save`, `email_rule_delete`, `email_catch_all`, `email_destination_add`, `email_destination_delete` (Email Routing, Aşama 7.2), `issue_panel_lets_encrypt` (panel sertifikası, Aşama 7.2), `rebuild_all` (yalnızca `acpalius-cli rebuild-all`; değer taşımaz, Aşama 7.3), `install_certificate`, `remove_certificate`, `set_force_https` (site sertifikası, aşağıya bakın), `set_cloudflare_token` (hesap kimliği + token; her panel hesabı yalnızca kendi token'ını bağlar: `Hesabım → Cloudflare hesabı`, tablo `cloudflare_accounts`; token Cloudflare'e ve `/zones` okumasına doğrulatılır, şifreli saklanır, son 4 karakteri ipucu olarak gösterilir), `set_notification`, `remove_notification`, `test_notification`). Tipli değer taşırlar; PHP INI metni IPC'den geçirilmez: doğrulanmış yönerge adları ve sınırlandırılmış skaler değerler taşınır. Yol veya komut taşınmaz.

Dosya işlemlerini daemon kendisi yapmaz: `runuser -u <site_user> -- acpalius-daemon files-helper <site dizini>` ile site kullanıcısı olarak çalışan bir yardımcı süreç yapar; yalnızca kurulumu tamamlanmış sitede. Arşiv: açarken her kayıt yolu denetlenir, bağ/aygıt/FIFO içeren arşiv bütünüyle reddedilir; en çok 50 000 dosya, 2 GiB ya da boş alanın yarısı (hangisi azsa), açılan/sıkıştırılan oranı 100'ü (8 MiB'tan sonra) aşarsa akış durdurulur ve açılanlar geri alınır; var olan dosya "atla" ya da "üzerine yaz" seçilir ve sayı/boyut raporu döner. Sözdizimi denetimi (`check`): gövdedeki metin kodu çalıştırmadan denetlenir; PHP için sitenin `/usr/bin/php<sürüm>` ikilisi `-n -l` ile, boş ortam ve 3 sn sınırla; JSON/TOML/YAML/XML (DTD yok)/INI/.env saf Rust ayrıştırıcılarla. Arama (`search`) bağları izlemez, 50 000 öğe/5 sn/200 sonuçla sınırlıdır. Site klasörü ile `htdocs`, `tmp`, `logs` silinemez, taşınamaz, yeniden adlandırılamaz, izinleri değiştirilemez. chmod yalnızca 0000–0777'dir (setuid/setgid/sticky yok), klasörde özyinelemeli ve "yalnız dosyalar / yalnız klasörler / ikisi" kapsamlıdır; bağlar hiçbir zaman izlenmez. `copy` bağları izlemez ve taşımaz. Tek istisna `repair` (sahipliği onar): root olan daemon yapar (`files/owner.rs`); yalnızca `htdocs`, `tmp`, `logs` altında, sahip her zaman sitenin kendi hesabıdır (ACpalius'un açtığı hesap doğrulanır), yol dizgesi kullanılmaz: her parça `O_NOFOLLOW` ile bir öncekine göre açılır, açık tanıtıcının kendisi düz dosya/klasör, tek adlı ve aynı disk ise `fchown` yapılır; bağ, ikinci sabit bağ, aygıt ve başka bağlama noktası sayılıp atlanır.

Daemon her açılışta `apply_server_config` işlemini kendisi de yapar.

### REST API

`Authorization: Bearer acp_…`; anahtar panelden üretilir. `GET`/`POST /api/v1/sites`, `GET`/`DELETE /api/v1/sites/<id>`, `GET /api/v1/jobs/<id>`, `GET`/`POST /api/v1/sites/<id>/ssh-keys`, `DELETE /api/v1/sites/<id>/ssh-keys/<anahtar>`. Değiştiren istekler 202 ve `job_id` döner.

Veritabanı ve Redis:

- `GET`/`POST /api/v1/sites/<id>/databases` (gövde: `{"engine":"mariadb","name":"app"}`; yanıt parolayı bir kez içerir)
- `DELETE /api/v1/sites/<id>/databases/<veritabanı>`
- `GET`/`PUT /api/v1/sites/<id>/redis` (gövde: `{"enabled":true,"memory_mb":64}`)

### Sunucudaki yerler

| Yol | İçerik |
|-----|--------|
| `/var/lib/acpalius/state.db` | Tek doğruluk kaynağı (dizin `3770`, dosya `0660 root:acpalius`) |
| `/home/<site_user>/` | Root-owned SFTP chroot; uygulama kökü `/home/<site_user>/htdocs/<domain>/`, PHP geçici dosyaları `tmp/`, PHP logları `logs/` |
| `/etc/acpalius/secret.key`, `nftables.conf`, `openresty/panel/` | Gizli değerlerin anahtarı (`0600`), güvenlik duvarı kuralları, panelin genel adının vhost'u ve sertifikası |
| `/etc/php/<sürüm>/fpm/conf.d/99-acpalius-custom.ini` | Yalnızca ACpalius'un ürettiği PHP override dosyası; dağıtımın `php.ini` dosyası değiştirilmez |
| `/etc/acpalius/` | Üretilen vhost, FPM pool'u ve Redis config'leri, SFTP açık anahtarları, Basic Auth parola dosyaları (`openresty/access/`), VCL (`varnish/`) |
| `/run/acpalius-redis/<site_user>/redis.sock` | Sitenin Redis soketi |
| `/var/log/acpalius/site_<id>/` | OpenResty logları (root sahipliğinde; site kullanıcısı yazamaz) |
| `/run/acpalius-varnish/` | OpenResty ile Varnish arasındaki soketler; site kullanıcıları giremez |

## Marka

`assets/logo.png` (tam logo) ve `assets/ikon.png` (simge) asıl dosyalardır. Panel, bunların `crates/acpalius-web/assets/` altındaki küçültülmüş kopyalarını (`logo.png`, `icon.png`, `favicon.png`) gömer. Asılları değişirse kopyalar da yeniden üretilmelidir.

## Arayüz

- Ayrıntılı tasarım `docs/UI-SPEC.md` içindedir ve adım adım uygulanır. **Adım 1 (token'lar ve sayfa kabukları) tamamlandı.**
- `assets/tokens.css` renk ve ölçülerin tek kaynağıdır; `base.css` sıfırlama ve yardımcı sınıfları, `layout.css` kabuğu (navbar, sidebar, footer), `components.css` bileşenleri çizer; `ui.js` modal, çekmece ve menüleri bağlar. Bir birim testi, token dosyası ve depoya alınan kütüphane CSS'leri dışında sabit renk yazılmasını engeller.
- Şablonlar: `layout.html` (baş ve footer) → `layout_main.html` (kullanıcı ve site alanı) / `layout_admin.html` (Admin Area).

- Arayüzde CSS framework'ü (Tabler/Bootstrap) kullanılmaz; stiller elde yazılmıştır (`docs/UI-SPEC.md`). Kullanılan MIT lisanslı satır içi SVG ikonlar `templates/web/icons/` altındadır; kütüphane sürümleri `VENDORED.md`'de yazar. CDN kullanılmaz.
- Marka rengi `#C70E2D` (`--ac-brand`); iskelet koyu lacivert, çalışma zemini açık gridir. Tek tema vardır.
- Yerleşim CloudPanel 2 kullanıcılarına tanıdık gelecek şekildedir: üstte ana menü, sitede sekmeler. CloudPanel'den kod, şablon, ikon veya görsel alınmaz.
- Site sekmelerinin tamamı görünür; henüz yazılmamış olanlar hangi fazda geleceğini söyler.
- Vhost ve dosya editörü CodeMirror 5'tir (MIT), diğer dosyalar gibi binary'ye gömülüdür.

## Değişmez kurallar

- **Yetki ayrımı:** web süreci root olmadan çalışır. Sistem işlemlerini yalnızca daemon, tipli IPC istekleriyle yapar.
- **Shell yok:** alt süreçler yalnızca argüman dizisiyle çağrılır; `sh -c` ve `bash -c` kullanılmaz. Her girdi işlemden önce tipli doğrulayıcıdan geçer.
- **Atomik yazma:** config dosyaları `.tmp` → `fsync` → sözdizimi testi → `rename` → reload sırasıyla değiştirilir; hata olursa önceki sürüm geri gelir.
- **PHP sunucu ayarları:** PHP sürümü başına ayrı tutulur. Panel yalnızca izin listesindeki (`acpalius-core` `SERVER_DIRECTIVES`) yönergeleri ve doğrulanmış basit değerleri alır. Modüller dosya yüklemeden, yalnızca kurulu FPM modülleri için etkinleştirilir/devre dışı bırakılır.
- **State-to-config:** sunucudaki her config `state.db`'den yeniden üretilebilmelidir.
- **Hata yönetimi:** üretim kodunda `unwrap()` ve `expect()` yoktur; hatalar `thiserror` ile tiplenir, `tracing` ile loglanır.
- **İzolasyon:** siteler arasında ortak FPM havuzu veya Redis olmaz. Site kullanıcılarının kabuğu `/usr/sbin/nologin`'dir; erişim yalnızca chroot'lu SFTP iledir.
- **Kullanılmayacaklar:** Docker, Podman, Supervisor, ClamAV, Postfix, Dovecot, Rspamd, PowerDNS, CSF.
- **PHP:** yalnızca 8.3 ve 8.4+. 8.2 ve öncesi desteklenmez.
- **Özgün kod:** CloudPanel veya başka bir kapalı kaynak panelin kodu, şablonu ya da dosya yapısı kopyalanmaz.

## Güvenlik kararları

- OpenResty logları site dizinine değil `/var/log/acpalius/` altına yazılır; aksi halde site kullanıcısı symlink ile root'a başka dosyalara yazdırabilir.
- FPM soketine OpenResty erişimi `listen.acl_users` ile verilir. Site kullanıcıları ortak bir gruba eklenmez.
- Sitelere ait IPC istekleri yalnızca `site_id` taşır; daemon ayarları `state.db`'den okuyup yeniden doğrular. Admin Area istekleri ise doğrulayıcılı tipler taşır (hostname, port, domain…). Dosya yöneticisi yol taşır, ama işlem root olarak değil site kullanıcısı olarak, site dizininden çıkmayacak şekilde yapılır.
- Elle düzenlenen vhost'u root çalışan OpenResty okur ve `openresty -t` güvenlik denetimi değildir. Bu yüzden yalnızca izin listesindeki direktifler kabul edilir: sitenin kendi domaini, port 80, proje dizini altındaki root, kendi logları ve FPM soketi. Denetimi web yapar, daemon tekrarlar. İzin listesi root yetkisini korur ama siteler arası izolasyonu garanti etmez: `..` içeren argümanlar reddedilir, ama değişken birleştirmeyle yol yine dışarı çıkarılabilir. Bu yüzden vhost yazma yetkisi yalnızca Admin'de kalmalıdır.
- Vhost'ta `location /` için `try_files` kullanılmaz: OpenResty'nin reddettiği symlink'i "dosya yok" sayıp front controller'ı 200 ile döndürür. `error_page 404 405 = @front` ile red 403 kalır; yalnızca olmayan dosya ve statik dosyanın kabul etmediği metodlar PHP'ye gider. Elle düzenlenmiş vhost'lar eski biçimde kalır; "varsayılana döndür" ile yenilenir.
- Ek PHP direktifleri yalnızca `ad = değer` satırlarıdır ve `php_value` olarak yazılır; `open_basedir` gibi ayrılmış adlar reddedilir.
- `disable_symlinks` denetimi root'a ait ev dizininden başlar (`from=/home/<site_user>`): `htdocs` dahil altındaki her klasörü site kullanıcısı bir bağla değiştirebileceği için proje dizininden başlatmak yetmez.
- Site kullanıcısının adı serbest olduğu için daemon yalnızca kendi açtığı hesaplara (`/etc/passwd` açıklaması `ACpalius site`, ev `/home/<ad>`, kabuk `nologin`) dokunur. Var olan bir hesabın adıyla site kurulamaz; o siteyi silmek hesabı ve dosyalarını bırakır.
- `/home` artık dağıtımın kendi iznindedir ve ev dizinleri SFTP chroot'u için `0755`'tir: bir site kullanıcısı (PHP dışından) diğer sitelerin kullanıcı adlarını ve üst klasör adlarını görebilir, `htdocs`, `tmp`, `logs` içine giremez.
- `openresty -t`, adayı içeren geçici bir ana config kopyasıyla çalıştırılır (`.tmp` dosyası `include *.conf` kapsamına girmez).
- SFTP yalnızca SSH anahtarıyla açıktır; chroot kuralları veritabanındaki etkin site kullanıcılarının açık listesiyle uygulanır.
- Root, site kullanıcısına ait dizinlerin içine inmez; bu işlemler (`php-fpm -t` dahil) `runuser` ile o kullanıcı olarak yapılır.
- Laravel'de `/storage/` yalnızca statik dosya sunar, altındaki PHP dosyaları 404 döner. Symfony'de `storage/` tamamen kapalıdır. `.env`, `.git`, `composer.*` ve `var/` her ikisinde kapalıdır.

**Panel:**

- Rol denetimi oturumu okuyan yerde yapılır (`CurrentUser`), tek tek sayfalarda değil; son yönetici silinemez ve rolü düşürülemez.
- Basic Auth ve IP kuralları Varnish açıkken öndeki sunucu bloğunda uygulanır; Varnish TCP'de dinlemez (yönetim kanalı yalnızca loopback'te ve gizli anahtarlıdır), böylece bir site diğerinin kurallarını atlayamaz.
- Vhost doğrulayıcısı `..` içeren her argümanı reddeder.
- Panel, alan adı yokken tüm adreslerde (`0.0.0.0:8870`, düz HTTP), alan adı varken yalnızca loopback'te dinler; root olarak çalışmayı reddeder ve doğrudan isteklerde yalnızca `localhost` ve IP adresi biçimindeki Host başlıklarını kabul eder (DNS rebinding: başka bir ad reddedilir). Dinleme adresi `acpalius-web.service.d/listen.conf` ile belirlenir (alan adı yok: `0.0.0.0`, var: `127.0.0.1`); güvenlik duvarı alan adı yokken panel portunu sabit açık tutar. `acpalius-web.service`'te artık `IPAddressDeny` yoktur. Genel ad ayarlanırsa OpenResty TLS ile aktarır: sunucunun kendi adresleri reddedilir, yalnızca kayıtlı ad kabul edilir, çerezler `Secure` olur.
- Barındırılan sitelerin kodu loopback'e ve sunucunun kendi adresine erişebildiği için, bağlantıyı açan soketin sahibi bir site hesabıysa (açıklaması `ACpalius site`) istek reddedilir (`/proc/net/tcp`). Sunucunun kendi adresi olmayan istemciler (ağdan gelenler) bu aramaya sokulmaz; sunucuya ait olup tabloda bulunamayan bağlantı reddedilir.
- Formlar CSRF belirteci taşır; oturum ve API anahtarlarının yalnızca SHA-256 özeti saklanır; TOTP kodu bir kez kullanılır.
- 2FA isteğe bağlıdır. Açmak parola, kapatmak parola ve kod ister; açıldığında diğer oturumlar kapanır. Kayıp telefon için sunucuda `acpalius-cli reset-2fa` 2FA'yı kapatır.
- `state.db` dizini sticky'dir: panel kullanıcısı veritabanını değiştirip root daemon'u bir symlink'e yönlendiremez.
- SQL, istemciye argümanla değil stdin ile verilir; veritabanı adı ve parola doğrulayıcısı daemon tarafında yeniden doğrulanan tiplerdir.
- TOTP sırları `state.db`'de düz metin durur; dosyayı yalnızca root ve `acpalius` grubu okuyabilir.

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

`crates/acpalius-daemon/tests/engines.rs`, daemon'un SQL'ini ve Redis config'ini gerçek sunuculara karşı sınar. Varsayılan olarak atlanır; gereken ortam değişkenleri dosyanın başında yazar ve yalnızca geçici sunucularla çalıştırılmalıdır.

### Uçtan uca test

**Yalnızca silinebilir bir Ubuntu 24.04 sunucusunda** çalıştırın; sunucu ayarlarını değiştirir.

```bash
sudo bash scripts/dev-setup-ubuntu.sh --with-rust --with-mariadb --with-postgresql --with-redis --with-varnish
. ~/.cargo/env && cargo build --release
sudo bash scripts/smoke-test.sh --yes-this-server-is-disposable
sudo bash scripts/panel-smoke-test.sh --yes-this-server-is-disposable
sudo bash scripts/services-smoke-test.sh --yes-this-server-is-disposable
sudo bash scripts/site-smoke-test.sh --yes-this-server-is-disposable
sudo bash scripts/access-smoke-test.sh --yes-this-server-is-disposable
sudo bash scripts/admin-smoke-test.sh --yes-this-server-is-disposable
sudo bash scripts/watchdog-smoke-test.sh --yes-this-server-is-disposable   # state.db dosyasını bilerek bozar, yedekten döndürür
# sunucuyu yeniden başlatın
sudo bash scripts/smoke-test.sh --after-reboot
```

## Kurulum

```bash
sudo bash scripts/dev-setup-ubuntu.sh --with-rust
. ~/.cargo/env && cargo build --release
sudo bash scripts/install.sh
sudo acpalius-cli create-admin yonetici
```

Veritabanı, Redis veya Varnish isteniyorsa `dev-setup-ubuntu.sh` komutuna ilgili `--with-…` bayrakları eklenir. Motor sonradan eklenecekse aynı komut bayrakla yeniden çalıştırılır, ardından `install.sh`.

Kurulum sonunda panel `https://SUNUCU-IP:8870` adresindedir; giriş bilgileri ekrana ve `/root/acpalius-admin.txt` dosyasına yazılır. Alan adı verilene kadar sertifika kendinden imzalıdır (`/etc/acpalius/panel-tls`), tarayıcı bir kez uyarır: kısa sürede Admin Area → Settings → Panel Access'ten alan adı ve Let's Encrypt verilmelidir (sonra panel loopback'e döner). İsteyen SSH tüneli de kullanabilir.

## Bilinen eksikler

- Site sertifikası (elle, Cloudflare Origin CA, Let's Encrypt) vardır; Cloudflare'den alan adı içe aktarma, SRV/CAA düzenleme ve Cloudflare dışı DNS için önerilen kayıtlar henüz yoktur.
- `acpalius-cli rebuild-all` ve `health` gerçek bir sunucuda denenmedi (Aşama 7.3).
- FrankenPHP henüz desteklenmez.
- 1.3 ile gelenler gerçek bir sunucuda denenmedi (`docs/KNOWN_ISSUES.md`).
- Varnish belleği sabittir (256 MB); Laravel/Symfony oturum çerezi veren sayfalar önbelleğe girmez.
- OpenResty ve PHP ayarları donanım profiline göre henüz değişmez; profiller yalnızca veritabanı motorlarını ayarlar.
- Redis diske yazmaz: servis yeniden başlayınca önbellek ve kuyruktaki işler silinir.
- Site disk limiti yalnızca `/home` `usrquota`/`uquota` ile bağlıysa uygulanır; değilse yöneticiye bir kez uyarı gider.
- Web logları (`/var/log/acpalius/site_<id>/`) sistemin `logrotate`'i ile günlük döndürülür ve 14 gün tutulur. PHP logları (`/home/<site_user>/logs/php-fpm.log`, `php-error.log`) site kullanıcısına ait dizinde olduğu için root onları açmaz: daemon her saat başı `/etc/acpalius/logrotate/<kullanıcı>.conf` dosyasını (yalnızca root yazar) üretir ve `runuser -u <kullanıcı> -- logrotate` ile o kullanıcı olarak çalıştırır. Günlük döner, 100 MB'ı geçen dosya günü beklemeden döner, 7 kopya tutulur, sıkıştırılır, `copytruncate` kullanılır (FPM dosyayı açık tutar). Durum dosyası `logs/.logrotate.state`'tir. Silinen sitenin config dosyası bir sonraki turda kaldırılır.
- Watchdog, trafik sınırı, log döndürme, yedekten dönüş, PHP servis ayarları ve yeni dizin yapısı WSL `Ubuntu-24.04` üzerinde yedi betikle denendi. Disk kotası (WSL'de yok), yeniden başlatma sonrası denetim ve gerçek bir VPS denenmedi.
- Uçtan uca testler yalnızca PHP 8.3/8.4 kurulumunu destekler; panelde 8.5 seçilirse ve kurulu değilse kurulum başarısız olur.

## Site sertifikası (SSL/TLS sekmesi, Aşama 2)

- **Kendi sertifikanız:** `/sites/{id}/ssl` sekmesinde PEM zinciri (önce site sertifikası, sonra ara sertifikalar) ve parolasız özel anahtar yapıştırılır. Web yalnızca biçimi denetler (`acpalius-core/src/certificate.rs`: `ChainPem`, `PrivateKeyPem`; blokları ayrıştırıp base64'ten başka hiçbir şey taşımayan temiz PEM olarak yeniden yazar, anahtar `Debug` ile yazdırılmaz) ve tipli IPC isteğini gönderir (`InstallCertificate { site_id, chain, key }`).
- **Daemon denetimi** (`acpalius-daemon/src/certificates.rs`, `openssl` argüman dizisiyle): sertifika okunabilir mi, süresi dolmuş/henüz başlamamış mı, site alan adını kapsıyor mu (`-checkhost`, joker `*.alan` kök alan adını kapsamaz), anahtar sertifikayla eşleşiyor mu (açık anahtar karşılaştırması). Hata kodları `CertProblem`: `ssl_format`, `ssl_encrypted`, `ssl_key`, `ssl_name`, `ssl_expired`, `ssl_early`; panel bunları TR/EN mesaja çevirir.
- **Saklama:** zincir `site_certificates.chain_pem`'de açık, özel anahtar `key_enc`'de ChaCha20-Poly1305 ile mühürlü (web süreci anahtarı hiç okumaz). Dosyalar `/etc/acpalius/ssl/site_<id>/fullchain.pem|privkey.pem`, klasör 0700, dosyalar 0600, root. Dosyalar eksikse (`heal`, `apply_site`) `state.db`'den yeniden yazılır.
- **Vhost:** sertifikası olan siteye `listen 443 ssl` (IPv4/IPv6), `http2 on`, `ssl_certificate*`, `ssl_protocols TLSv1.2 TLSv1.3` eklenir; Varnish'li sitede TLS'i ziyaretçiye bakan blok sonlandırır. "HTTP'yi HTTPS'e yönlendir" anahtarı `if ($scheme = http) { return 301 … }` ekler (yeni sertifika yüklenince seçim korunur). Her değişiklik `openresty -t` ile sınanır; reddedilirse dosyalar ve veritabanı satırı eski haline döner.
- **Denetim kaydı:** `ssl.install`, `ssl.remove`, `ssl.force_https`, `ssl.allow_http` (başarılı/başarısız); anahtar hiçbir kayıtta yoktur.
- **Bilinen sınırlar:** Varnish'li sitelerde arka uç PHP'ye `HTTPS` bilgisini `X-Forwarded-Proto` taşır (FastCGI `HTTPS` parametresi ayarlanmaz); bilinmeyen alan adı için 443'te varsayılan sunucu yoktur (ilk TLS'li site cevap verir); zincirin güvenilir bir köke bağlandığı denetlenmez, `openresty -t` yalnızca dosyaların okunabilirliğini doğrular.

## Site DNS kayıtları (DNS sekmesi, Aşama 3)

- **Hesap kuralı:** DNS işlemleri her zaman **işlemi yapan hesabın kendi Cloudflare token'ı** ile yapılır (IPC isteği `user_id` taşır, web oturumdan doldurur; gövdedeki `user_id` yok sayılır). Kimsenin token'ı başkasına ödünç verilmez. Admin başka kullanıcının sitesinde DNS yapabilir, ama alan adı **admin'in kendi** Cloudflare hesabında yoksa bölge bulunamaz (`dns_no_zone`) ve DNS işlemi olmaz; SSL işlemleri etkilenmez.
- **Bölge eşlemesi:** Alan adından başlayıp bir üst adlara doğru `GET /zones?name=…` denenir (yalnızca TLD denenmez); ilk bulunan bölge kullanılır.
- **Kayıtlar:** A, AAAA, CNAME, TXT, MX eklenir, değiştirilir, silinir; A/AAAA/CNAME için proxy (turuncu bulut) anahtarı vardır. SRV/CAA gibi diğer türler listelenir ama bu aşamada düzenlenmez. Ad her zaman site alan adının içindedir (`@`, `www`, `a.b`, `*`; başka bir alan adı yazılırsa onun altına eklenir, dışına çıkamaz). İçerik türüne göre doğrulanır (IPv4, IPv6, ana makine adı, TXT ≤450 karakter), TTL `auto` ya da 60–86400, proxy açıkken TTL otomatik, MX için öncelik şart, kök adda CNAME yok (`acpalius-core/src/dns.rs`).
- **Savunma:** Daemon her isteği yeniden doğrular. Kayıt kimliğiyle gelen değiştirme/silme/proxy işleminde önce kayıt Cloudflare'den okunur; adı site alan adının dışındaysa `dns_foreign` ile reddedilir (aynı bölgedeki başka sitelerin kayıtlarına dokunulamaz). Cloudflare hata ayrıntıları yalnızca günlüğe gider, token hiçbir yerde yazılmaz.
- **Eşitleme:** Yerel kopya tutulmaz; sayfa her açıldığında ve "Cloudflare ile eşitle" düğmesinde kayıtlar doğrudan Cloudflare'den okunur, bu yüzden kayma (drift) olamaz. "Bu sunucuyu gösteriyor" rozeti, alan adının A kaydı sunucu IP'siyle aynı mı diye bakar.
- **Denetim kaydı:** `dns.save`, `dns.delete`, `dns.proxy` (site, tür, ad; kayıt içeriği ve token yok).
- **Henüz yok:** Hesaptaki bölgelerden site içe aktarma, SRV/CAA düzenleme, Cloudflare dışı DNS sağlayıcılarında önerilen kayıt listesi.

## Cloudflare şifreleme modu ve Origin CA (SSL/TLS sekmesi, Aşama 4)

- **Cloudflare kartı** yalnızca kendi Cloudflare hesabını bağlamış hesapta çalışır (aynı kural: işlemi yapanın kendi token'ı). Sekme açılırken bölgenin şifreleme modu ve alan adının proxy'li olup olmadığı okunur.
- **Mod:** yalnızca **Full** ve **Full (strict)** seçilebilir (`ChosenMode`); `off` ve `flexible` trafiği sunucuya şifresiz yollar, istek tipinde bile yoktur. Bölge zaten bu zayıf modlardaysa kart uyarı gösterir. `PATCH /zones/{id}/settings/ssl`.
- **Origin CA sertifikası:** Daemon bu sunucuda yeni bir EC anahtarı ve CSR üretir (`openssl req`, argüman dizisi, anahtar yalnızca 0700 çalışma klasöründe, iş bitince silinir), Cloudflare `POST /certificates` ile alan adı ve `*.alan` için imzalatır (15 yıl, 1 yıl veya 90 gün), dönen sertifika manuel sertifikayla aynı hattan geçer: openssl denetimi, mühürlü saklama, vhost, `openresty -t`, hata olursa geri alma. Kaynak `cloudflare_origin` olarak kaydedilir. Bölge hesapta yoksa anahtar hiç üretilmez.
- **Önemli:** Origin CA sertifikasına tarayıcılar güvenmez; proxy açıkken **Full (strict)** ile kullanılır. Kart bunu söyler.
- **Denetim kaydı:** `cloudflare.ssl_mode.full|strict`, `cloudflare.origin_cert`.
- **Not:** Origin CA uç noktası için token'da "SSL and Certificates: Edit" izni gerekir (hesap kartındaki ipucunda yazıyor); gerçek Cloudflare ile denenmedi.

## Let's Encrypt (SSL/TLS sekmesi, Aşama 5)

* **E-posta:** Her panel hesabının bir e-posta adresi vardır (`users.email`). Kullanıcı eklenirken zorunludur; kişi kendi adresini `/account` sayfasındaki E-posta kartından değiştirir (`POST /account/email`, yalnızca kendi hesabı). Adres Let's Encrypt hesabının iletişim adresidir ve yalnızca daemon üzerinden Let's Encrypt'e gider. Adresi olmayan hesap sertifika isteyemez (`acme_no_email`).
* **ACME hesabı:** Her panel kullanıcısı ve her sunucu için (gerçek / deneme) ayrı bir ACME hesabı vardır (`acme_accounts`). ES256 anahtarı daemon'da üretilir, ChaCha20-Poly1305 ile mühürlenip saklanır, hiçbir sayfaya ve loga girmez. Adres değişirse hesabın iletişim adresi bir sonraki istekte güncellenir.
* **İstemci:** `acpalius-daemon/src/acme.rs` RFC 8555'i kendisi konuşur (JWS/ES256, nonce, sipariş, challenge, finalize). Taşıma bir trait'tir; testler betikli bir CA ile çalışır. Yalnızca HTTPS, yönlendirme yok.
* **İki kanıt yöntemi:**
  * **HTTP-01:** Token, yalnızca root'un yazdığı ve web sunucusunun okuduğu `/var/lib/acpalius-acme` klasörüne yazılır; her vhost'ta `location ^~ /.well-known/acme-challenge/ { alias …; auth_basic off; allow all; }` bulunur (Varnish'te ön blokta). Token bitince silinir. İstekten önce vhost yeniden uygulanır, böylece eski vhost'larda da bu konum olur.
  * **DNS-01:** `_acme-challenge.<alan>` TXT kaydı yalnızca isteyen kişinin kendi Cloudflare token'ıyla oluşturulur ve işi bitince (yalnızca kendi değeri) silinir. **Joker (`*.alan`) yalnızca DNS-01 ile** alınır ve `www`'yu kapsar. Cloudflare dışı DNS kullanan siteler yalnızca HTTP-01 kullanır.
* **Adlar:** `alan` + `www.alan` (varsayılan) ya da `alan` + `*.alan`. İstek (CSR) openssl ile üretilir, adlar `subjectAltName` olarak yazılır; anahtar iş bitince diskten silinir. Sertifika, elle yüklenenle aynı yoldan (`install_with`, kaynak `letsencrypt`) denetlenir, mühürlenir ve vhost'a bağlanır; OpenResty reddederse önceki hâl geri gelir.
* **Yenileme:** Daemon saatte bir bakar; bitmesine 30 günden az kalan `letsencrypt` sertifikaları kayıtlı plan ve kullanıcıyla yeniler (`site_acme`). Başarısız deneme 12 saat sonra yeniden denenir. Her yenileme denetim günlüğüne (`ssl.renew`, aktör `system`) yazılır; başarısızlık ayrıca uyarı olayı (`letsencrypt`) olur ve sekmede görünür. Sertifika kaldırılınca yenileme de durur.
* **Deneme sunucusu:** Yalnızca admin, `Admin Area → Settings → Let's Encrypt sunucusu` kartından (`POST /admin/settings/acme`, IPC `SetAcmeStaging`) açar; ayar `settings.acme_staging`.
* **Uyarı:** Cloudflare proxy'si açıkken ve mod `strict` değilken sekme, Full (strict) seçilmesini önerir.
* **Yetki:** `IssueLetsEncrypt` isteği oturum sahibinin `user_id`'sini ve site sahipliğini taşır (oturum katmanı site erişimini denetler); gövdedeki `user_id` yok sayılır.
* **CLAUDE.md notu:** İstisna 3 listesine "Let's Encrypt planı (yöntem, www, joker) ve deneme sunucusu anahtarı" tipli değerleri olarak eklenmelidir; CLAUDE.md depoda olmadığı için burada belirtilir.

## Cloudflare / DNS / SSL özeti (Aşama 6)

**Denetim günlüğü (`audit_log`)**

| Eylem | Kayıt |
|---|---|
| Cloudflare token kaydı / silme | `cloudflare.save`, `cloudflare.remove` |
| DNS kaydı ekle-değiştir / sil / proxy | `dns.save`, `dns.delete`, `dns.proxy` |
| Cloudflare şifreleme modu | `cloudflare.ssl_mode.full`, `cloudflare.ssl_mode.strict` |
| Origin CA sertifikası | `cloudflare.origin_cert` |
| Elle sertifika yükleme / kaldırma / HTTPS yönlendirme | `ssl.install`, `ssl.remove`, `ssl.force_https`, `ssl.allow_http` |
| Let's Encrypt isteği (kullanıcı) | `ssl.letsencrypt` |
| Let's Encrypt yenileme (daemon, aktör `system`) | `ssl.renew` (başarılı / başarısız) |
| Deneme sunucusu anahtarı | `ssl.acme_server` |
| E-posta değişikliği | `email.change` |

**Yetki:** Cloudflare, DNS ve SSL isteklerinde `user_id` her zaman oturumdan gelir, gövdedeki değer yok sayılır (testli). Site sekmeleri oturum katmanındaki izin listesiyle (`MANAGER_AREAS`) site sahipliğine bağlanır; başka sitenin `ssl`, `dns`, `letsencrypt`, `cf-mode`, `origin` adresleri yöneticiye 403 döner (`tests/roles.rs`). Admin tüm sitelerde SSL yapabilir ama DNS ve Cloudflare işlemlerinde yalnızca kendi token'ını kullanır.

**Gizli değerler:** Cloudflare token'ları, sertifika özel anahtarları ve ACME hesap anahtarları ChaCha20-Poly1305 ile mühürlü saklanır; sayfalara, API yanıtlarına ve loglara girmez (`Debug` yazdırması gizlidir, anahtarın üretildiği geçici klasör iş bitince silinir).

**Arayüz (bu aşamada düzeltilenler):** site sekmeleri sığmayınca alt satıra sarar; işlem sonuçları ve biten görevler sağ üstte kapanabilir bildirim olarak çıkar ve kendiliğinden kaybolur; Siteler listesinde tek satırlık küçük filtre ve tek "Sınırlar" sütunu; dosya yöneticisinde her zaman görünen dizin ağacı, "Yolu kopyala" ve yalnızca metin dosyalarında Düzenle; SSL sekmesinde yöntem seçimi (yalnızca seçilen form açık); site ayarlarında `?` ile açılan açıklama pencereleri; Redis bağlantı bilgileri (soket, URL, Laravel ve WordPress örnekleri); site kullanıcısı/SFTP bilgileri tablo.

**Kurulum notu:** Daemon `/usr/local/sbin/acpalius-daemon` yolundan çalışır; ikilileri elle kopyalamayın, `scripts/install.sh` çalıştırın. Eski bir daemon yeni migration'ları uygulamaz ve panel `no such table` hatası verir.

**CLAUDE.md:** İstisna 3'e "Let's Encrypt planı (yöntem, www, joker), deneme sunucusu anahtarı, DNS kaydı girdisi, Cloudflare şifreleme modu ve Origin sertifika süresi" tipli değerleri eklenmelidir. `CLAUDE.md` depoda tutulmadığı için bu not burada durur.

**Gerçek ortamda denenmesi gerekenler:** Let's Encrypt deneme sunucusu ile HTTP-01 ve DNS-01 (joker dahil), OpenResty'nin challenge konumunu ve 443 bloğunu kabulü, Cloudflare Origin CA ve mod değişikliği, tarayıcıda yeni arayüz.

## Cron Jobs ve Logs (Aşama 7.1)

**Cron Jobs (`/sites/{id}/cron`).** Serbest komut yoktur; `acpalius-core/src/cron.rs` tipli görev türleri tanımlar: `php_script` (proje klasöründe göreli `.php` yolu; `..`, mutlak yol, kontrol/kabuk karakteri ve `-` ile başlama reddedilir + en çok 16 düz argüman: harf, rakam ve `. _ : / = @ , + -`, en çok 100 karakter), `laravel_schedule` (`php artisan schedule:run`, yalnızca Laravel siteleri) ve `symfony_console` (`php bin/console <komut>`, yalnızca Symfony siteleri; komut sabit listeden veya `app:` ad alanından). Zamanlama 5 alanlı cron ifadesi veya hazır ayar (her dakika, 5 dk, saatlik, günlük, haftalık); liste, aralık ve adım desteklenir, `@` kısayolları ve ay/gün adları yoktur, gün ile haftanın günü birlikte verilemez (cron "veya", systemd "ve" der). İfade, değerleri açarak `OnCalendar=` biçimine çevrilir. Site başına en çok 20 görev; yalnızca kurulmuş (`active`) siteye eklenir.

* Tablo `site_cron_jobs` (migration 0016): `kind`, `target`, `args`, `schedule`, `enabled`, `run_requested`. Site silinince satırlar da gider. Her değişiklik aynı işlemde `sync_cron` işi kuyruğa atar; IPC'de komut/yol yoktur.
* Daemon (`acpalius-daemon/src/cron.rs`) her görev için `acpalius-cron-<site_user>-<id>.service` (Type=oneshot) ve `.timer` üretir. Service, FPM kafesiyle aynı yönergeleri taşır: `User/Group=<site_user>`, `ProtectSystem=strict`, `ProtectHome=tmpfs`, `BindPaths`, `ReadWritePaths`, `NoNewPrivileges`, `PrivateTmp`, `PrivateDevices`, `SystemCallFilter=@system-service`, `MemoryHigh/Max`, `CPUQuota`, `TasksMax=64`, `TimeoutStartSec=300`; `WorkingDirectory` proje klasörüdür. Dosyalar `.acpalius-stage` altında hazırlanır, service `systemd-analyze verify` ile sınanır, atomik değişir, `daemon-reload` başarısızsa eski dosyalar geri konur. Kalkan görevlerin unit'leri silinir; başka hesabın unit'lerine dokunulmaz (ad yalnızca `<sayı>` ile eşleşir).
* "Şimdi çalıştır" `run_requested` bayrağını koyar; daemon `systemctl start --no-block` yapıp bayrağı temizler. Duraklatma timer'ı kapatır, service dosyası kalır. Askıdaki (`suspended`) sitede timer'lar kapalıdır.
* `state.db`'den yeniden üretim: `heal` (açılışta) ve `apply_site` cron unit'lerini de denetler/yazar (PHP sürümü değişince komutlar güncellenir); site silinirken unit'ler önce kaldırılır.
* Son çalışma/çıkış kodu/sonraki çalışma saklanmaz; `cron_status` her sayfa açılışında systemd'den okunur (`--timestamp=unix`). Daemon yanıt vermezse görevler "henüz çalışmadı" görünür ve uyarı rozeti çıkar.
* Yetki: `cron` ve `logs` `MANAGER_AREAS` içindedir (Admin ve yalnızca ilgili sitenin yöneticisi); başka siteye 403, başka sitenin görev numarası kendi sitesi altında 404 döner (`tests/cron.rs`, `tests/site_logs.rs`).
* Denetim: `cron.create`, `cron.toggle`, `cron.delete`, `cron.run` (`site <id> …`).

**Logs (`/sites/{id}/logs`).** Salt okunur, dört kaynak: OpenResty erişim (`/var/log/acpalius/site_<id>/access.log`), OpenResty hata (`error.log`), PHP-FPM (`/home/<site_user>/logs/php-fpm.log`), PHP hata (`php-error.log`). Kaynak, satır sayısı (100/250/500) ve süzgeç tipli değerdir (`acpalius-core/src/logs.rs`); sayfadan yol gelmez. Kural: root daemon site kullanıcısının `logs/` dizinine inmez. Web logları daemon'ca root olarak kendi klasöründen okunur; PHP logları `files-helper` ile `runuser` altında site kullanıcısı olarak okunur. İkisinde de klasör bağ olmamalı, dosya `O_NOFOLLOW` ile açılır ve açık tanıtıcıda düzenli dosya olduğu doğrulanır (bağ → 403 "okunamıyor"). Okuma saf Rust: dosyanın son 4 MiB'ına bakılır, düz metin süzgeci büyük/küçük harfe bakmaz (desen değildir), en yeni satırlar alınır, yanıt en çok 512 KiB, satır en çok 8 KiB; kontrol karakterleri `�` olur. `/logs/view` yalnızca günlük bloğunu (htmx ile elle yenileme ve 5/15/30 sn otomatik yenileme), `/logs/download` süzgeçli `text/plain` ekini (`Content-Disposition: attachment`, `nosniff`) verir; indirmede satır sınırı yoktur, 512 KiB sınırı vardır. Koyu kod bloğu `--cp-code-bg`, `--cp-font-mono` ve `--ac-brand` sol çizgisiyle çizilir; `components.css`'te sabit renk yoktur.

**Doğrulama.** `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` ve `cargo test --workspace` Linux'ta (Ubuntu 24.04) çalıştırılmalıdır; Windows'ta `certificates::text_openssl…` ve `files::a_search_finds…` testleri eskiden beri düşer (bu değişiklikten bağımsız). Gerçek systemd'de denenmesi gerekenler: `OnCalendar` çevirisi (`systemd-analyze calendar`), `--timestamp=unix` çıktısı, cron service'in kafes içinde PHP'yi çalıştırması, "Şimdi çalıştır".

## Panel sertifikası ve Email Routing (Aşama 7.2)

> **v1.0.8'de Email Routing kaldırıldı** (site Email sekmesi, `email.rs`, `email_routing.rs`, ilgili IPC istekleri ve testler). Aşağıdaki Email Routing metni yalnızca tarihçedir; panel Let's Encrypt kısmı geçerlidir.

**Cron servisi denetimi.** `templates/systemd/cron-site.service` FPM kafesiyle aynı sertleştirmeyi taşır: `ProtectSystem=strict` ile birlikte `ReadWritePaths={{ site_dir }}/htdocs {{ site_dir }}/tmp {{ site_dir }}/logs` vardır (`php-fpm-site.service` ile aynı üç yol); bu aşamada değişiklik gerekmedi.

### Panel alan adı için Let's Encrypt (Admin → Settings → Panel Access)

* **Yöntem.** Mevcut RFC 8555 istemcisi (`acpalius-daemon/src/acme.rs`) aynen kullanılır; site akışı `obtain` adlı ortak bir işleve ayrıldı (`dispatch/letsencrypt.rs`), site ve panel aynı hesap/sipariş/kanıt kodunu çalıştırır. Yalnızca panelin kayıtlı genel adı sipariş edilir: `www` ve joker yoktur (`AcmePlan::new(yöntem, false, false)`).
* **HTTP-01.** Panelin 80 numaralı vhost'una `/.well-known/acme-challenge/` konumu eklendi (`templates/openresty/panel.conf`, kök dizin `/var/lib/acpalius-acme`); geri kalan istekler HTTPS'e yönlenir. Sipariş öncesi panel vhost'u yeniden yazılır, eski kurulumlarda da konum bulunur.
* **DNS-01.** `_acme-challenge` TXT kaydı yalnızca isteyen yöneticinin kendi Cloudflare token'ıyla açılır ve işi bitince silinir (site akışıyla aynı kod).
* **IPC.** `IssuePanelLetsEncrypt { user_id, method }`; `user_id` oturumdan gelir, gövdedeki değer yok sayılır. Daemon rolü yeniden denetler (`accounts::role_of`; yönetici değilse `acme_not_admin`) ve panelin genel adı yoksa `acme_no_panel` döner. Form: `POST /admin/settings/panel/letsencrypt` (yalnızca Admin; yönetici olmayan 403).
* **Sertifikayı koruma.** Yeni sertifika önce `openssl` ile denetlenir (ad, süre, anahtar eşleşmesi), sonra `panel_access::replace_certificate` eskisini `*.pem.bak` olarak yedekler (`0600`), yenisini yazar, vhost'u yeniden üretir ve `openresty -t` çalıştırır; **test ya da yeniden yükleme başarısız olursa eski sertifika ve anahtar geri konur** (`ssl_config` hatası, `panel_acme` satırı yazılmaz). Aynı yedekleme, `SetPanelAccess` ile elle sertifika yüklenirken de çalışır (daha önce yeni dosyalar testten önce eskilerin üstüne yazılıyordu).
* **Yenileme.** Tablo `panel_acme` (migration 0017, tek satır): yöntem, alan adı, zincir, mühürlü anahtar (ChaCha20-Poly1305), bitiş, son deneme/hata. Daemon saatte bir bakar (site yenilemeyle aynı döngü); bitmesine 30 günden az kalınca ve son denemeden 12 saat geçmişse aynı yöneticinin hesabıyla yeniler. Denetim kaydı `panel.ssl_renew` (aktör `system`); başarısızlık uyarı olayı (`letsencrypt`) olur ve kartta kodu görünür. Yönetici elle sertifika yükler, kendinden imzalıya döner ya da adı değiştirirse yenileme durur (`panel_acme` silinir).
* **`state.db`'den yeniden üretim.** Açılışta `restore_panel_certificate`, dosyalar eksik ya da farklıysa `panel_acme`'deki sertifikayı ve anahtarı yeniden yazar; sonra vhost yazılır.
* **Denetim kaydı:** `panel.letsencrypt` (yöntem), `panel.ssl_renew`.

### Cloudflare Email Routing (`/sites/{id}/email`)

* **Kapsam ve yetki.** Her işlem yalnızca işlemi yapan kişinin kendi Cloudflare token'ıyla yapılır (DNS ile aynı yol: `dns_access`). Sekme `MANAGER_AREAS` içindedir (Admin ve yalnızca ilgili sitenin yöneticisi; başka siteye 403). Token hiçbir sayfaya, loga veya denetim kaydına girmez.
* **Yalnızca bölgenin kendisi.** Email Routing bölge geneline işlediği için yalnızca alan adı Cloudflare'de **kendi başına bir bölge** olan siteler için sunulur; `shop.example.com` gibi bir alt alan adı bölge `example.com` ile eşleşirse işlem `email_apex` ile reddedilir (catch-all ve aç/kapat başka alan adlarına dokunamasın diye).
* **Kurallar yalnızca sitenin alan adı için.** Web yalnızca yerel kısım (`LocalPart`: küçük harf, rakam, `. _ + -`) ve eylem gönderir; **eşleştirici (`yerel@alan`) daemon'da sitenin alan adından üretilir**, istekte alan adı yoktur (`deny_unknown_fields`). Bir kural değiştirilmeden/silinmeden önce Cloudflare'den okunur ve eşleştiricisi tam olarak tek bir `to` literal'i olarak sitenin alan adındaysa kabul edilir; aksi hâlde `dns_foreign` (catch-all kuralının kimliği de bu yolla silinemez). Listede de yalnızca bu kurallar görünür.
* **Eylemler:** bir doğrulanmış hedefe ilet (`Forward`) ya da at (`Drop`). Hedef, hesabın hedef adres listesinde **doğrulanmış** değilse `email_unverified`, hiç yoksa `dns_invalid` döner ve hiçbir yazma isteği gönderilmez. Başka eylemler (Worker vb.) listede "başka yerde ayarlı" görünür, panel onları değiştirmez.
* **Hedef adresler hesaba aittir** (alan adına değil): eklenince Cloudflare doğrulama iletisi yollar; silme yalnızca hesabın kendi listesindeki bir kimlik için çalışır (`dns_foreign`). Arayüz, silmenin hesaptaki tüm alan adlarını etkilediğini söyler.
* **Uç noktalar:** `GET/POST /zones/{id}/email/routing/enable|disable`, `…/rules` (liste, oluştur, `PUT`/`DELETE` kimlikle), `…/rules/catch_all`, `GET /zones/{id}` (hesap kimliği), `…/accounts/{hesap}/email/routing/addresses`.
* **Yollar:** `GET /sites/{id}/email`, `POST …/routing`, `…/rule`, `…/rule/delete`, `…/catch-all`, `…/destination`, `…/destination/delete`.
* **Denetim kaydı:** `email.routing_on`, `email.routing_off`, `email.rule_save`, `email.rule_delete`, `email.catch_all`, `email.destination_add`, `email.destination_delete` (detay `site <id> …`; hedef adres dışında kişisel veri yoktur).
* **Yeni hata kodları:** `email_apex`, `email_unverified` (`DnsProblem`'e eklendi; TR/EN metinleri `i18n.rs`).
* **Testler:** çekirdek `email/tests.rs` (doğrulayıcılar, `local_in`), daemon `email_routing/tests.rs` (JSON ayrıştırma, matcher üretimi, başka alan adının kuralı), `dispatch::tests::email` (token sahipliği, bölge/alt alan adı, başka alan adının kuralı değiştirilemez/silinemez, catch-all kimliği silinemez, doğrulanmamış hedef, yabancı hedef kimliği), web `tests/email.rs` (tip denetimi, oturum `user_id`, 403, denetim kaydı, gizli değer yokluğu).
* **Gerçek Cloudflare ile denenmedi.** Token'da "Email Routing Rules: Edit", "Email Routing Addresses: Edit" (hesap) ve "Zone: Read" izinleri gerekir; `enable`/`disable` uç noktaları Cloudflare belgelerinde "eski" olarak geçebilir, gerçek hesapta denenmeli.

**CLAUDE.md notu:** İstisna 3'e "panel Let's Encrypt isteği (yöntem) ve Email Routing kuralı (yerel kısım, eylem), catch-all, hedef adres" tipli değerleri eklenmelidir; CLAUDE.md depoda olmadığı için burada belirtilir.

**Gerçek ortamda denenmesi gerekenler (7.2):** panel alan adı için deneme sunucusuyla HTTP-01 ve DNS-01; OpenResty'nin panelin 80 numaralı bloğundaki challenge konumunu kabulü ve sertifika değişiminde reload; Email Routing'in gerçek bir bölgede açılması, kural/catch-all/hedef adres akışı.


## Acil durum CLI, gömülü yazı tipleri ve altbilgi (Aşama 7.3)

### `acpalius-cli rebuild-all`

* Daemon'a değer taşımayan `RebuildAll` isteği gönderir (`/run/acpalius/daemon.sock`; `--socket` ile değişir). Daemon (`dispatch/rebuild.rs`) `heal`'in tersine **dosyalar sağlam görünse de** her şeyi `state.db`'den yeniden yazar: önce sunucu ayarları (`apply_server_config`: sshd ve SFTP eşleştirmesi, panel vhost'u ve sertifikası, güvenlik duvarı, OpenResty/Redis ayarları, Varnish), sonra her **aktif** site için kafes (FPM unit'i), Varnish VCL, sertifika dosyaları, vhost, cron timer'ları, SFTP SSH anahtarları ve Redis. Her yazma, normal yoldaki gibi atomiktir (`.tmp` → fsync → test → rename → reload); `gate` kilidi altında, site site yapılır.
* Bir site başarısız olursa diğerlerine devam eder; rapor (`RebuildReport`) her sitenin adını ve kısa hata iletisini taşır (yol, komut veya gizli değer yok). Başarısızlık varsa çıkış kodu sıfırdan farklıdır.
* Askıdaki (`suspended`) ve kurulumu yarım kalmış siteler `heal` gibi atlanır.
* Testler: `dispatch::jobs::tests` (sağlam görünen ama elle bozulmuş dosyalar yeniden yazılır, ardından `heal` 0 döner; bir site hata verince rapor onu adıyla söyler), `acpalius-cli/tests/daemon.rs` (sahte daemon ile gerçek ikili).

### `acpalius-cli health`

Tek çıktıda dört denetim; hiçbiri diğerini gizlemez:

| Denetim | Nasıl | Başarısız sayılır |
|---|---|---|
| daemon | soket `Ping` (10 sn bekler) | yanıt yok |
| state.db | `PRAGMA integrity_check` (dosya oluşturulmaz) | `ok` dışında bir yanıt ya da dosya açılamıyor |
| services | `Services` isteği | OpenResty, daemon veya web çalışmıyor; herhangi bir unit `failed` |
| disk | `SystemInfo` | %92 ve üstü (%85 ve üstü uyarı; watchdog eşikleriyle aynı) |

Çıkış kodu, hiç `FAIL` yoksa 0'dır (uyarı sunucuyu sağlıksız yapmaz). Daemon yanıt vermiyorsa servis ve disk "denenmedi" der, state.db yine denetlenir. Askıdaki bir sitenin durmuş Redis'i hata sayılmaz.

### Gömülü yazı tipleri (sıfır CDN)

* `crates/acpalius-web/assets/fonts/` altında Roboto (400/500/700), Roboto Condensed (400/700) ve JetBrains Mono (400/700) `.woff2` dosyaları (`latin` ve `latin-ext`; ğ ş İ ı ç ö ü ikincisindedir) ile üç `LICENSE-*.txt` bulunur. Kaynak: `@fontsource` 5.3.1 paketleri (SIL OFL 1.1); paket bütünlüğü `sha512` ile doğrulandı. `assets/fonts.css` `@font-face` kurallarını taşır (`font-display: swap`, `unicode-range`).
* Dosyalar `rust-embed` ile gömülür, `/assets/fonts/{dosya}` altında sunulur (`font/woff2`, `Cache-Control: public, max-age=31536000, immutable`; sayfalar `no-store` kalır). `VENDORED.md` lisans, telif ve her dosyanın SHA-256 özetini kaydeder. `.gitattributes`'a `*.woff2 binary` eklendi (`assets/** eol=lf` ikili dosyayı bozmasın).
* Testler: `assets.rs` birim testleri (her `@font-face` gömülü gerçek bir woff2'yi gösterir, Türkçe harfler kapsanır, lisanslar gömülüdür), `tests/fonts.rs` (başlıklar, 404, sayfalar başka bir sunucu adı anmaz).

### Altbilgi

"CPalius Forum" bağlantısı `https://www.cpalius.com/tr/forums/forum/acpalius` adresine gider (`templates/web/layout.html`, `rel="noreferrer"`; `tests/fonts.rs` denetler).

**CLAUDE.md notu:** Depoda olmadığı için burada: İstisna 2'ye "günlükler site kullanıcısı olarak okunur" satırı (Aşama 7.1) ve İstisna 3'e panel Let's Encrypt/Email Routing tipli değerleri (Aşama 7.2) hâlâ eklenmelidir. `RebuildAll` yeni bir tipli değer taşımaz; yalnızca root'un `acpalius-cli`'sinden çağrılması amaçlanır (soket `acpalius` grubuna açık olduğundan web de gönderebilirdi, ancak web'de böyle bir yol yoktur).

**Gerçek ortamda denenmesi gerekenler (7.3):** `rebuild-all` ile dolu bir sunucuda tüm unit'lerin yeniden yazılması ve `openresty` reload; `health` çıktısı; yazı tiplerinin gerçek tarayıcıda yüklenmesi (ağ sekmesinde yalnızca kendi adresin görünmeli).

## Aşama 8: Kurulum sayfası, site gösterge paneli, root girişi (v1.0.2)

### İlk kurulum sayfası (`/setup`)

* Panelde hiç hesap yokken `/login` isteği `/setup`'a yönlenir. Sayfa kullanıcı adı (`Username` kuralları), parola (12–256 karakter) ve tekrarını ister.
* `accounts::create_first_admin` tek `INSERT ... SELECT ... WHERE NOT EXISTS (SELECT 1 FROM users)` ile çalışır: iki kişi aynı anda gönderirse yalnızca biri kazanır, diğeri `/login`'e döner. Hesap oluşunca `/setup` GET ve POST her zaman `/login`'e yönlenir.
* Oluşan hesap Admin'dir, iki adımlı giriş kapalıdır; kişi doğrudan oturumla içeri alınır (`open_session`). Denemeler `setup:<adres>` anahtarıyla hız sınırına tabidir (giriş sayfasını kilitlemez).
* `install-server.sh` artık varsayılan olarak yönetici oluşturmaz; `--admin AD` verilirse eskisi gibi rastgele parolalı hesap üretir ve `/root/acpalius-admin.txt` dosyasına yazar. **Risk:** adresi ilk açan kişi yönetici olur; kurulum çıktısı bunu söyler. Alan adı + HTTPS verilince panel loopback'e döner.
* Testler: `tests/setup.rs` (yönlendirme, ilk yönetici, kapanma, yarış, kötü girdi, hız sınırı), `db::accounts::tests`.

### Site gösterge paneli

* `/sites/{id}` artık gösterge panelidir; formlar `/sites/{id}/settings` altındadır (yönlendirmeler buna göre). `MANAGER_AREAS` içine `settings`, `metrics`, `stats` eklendi: Site Manager yalnızca kendi sitesinde görür, başka sitede 403.
* Kartlar: bellek ve işlemci (canlı, limite oranla), bu ayki trafik (`traffic::usage_state`), disk ve veritabanı boyutları (`/sites/{id}/stats`, sayfa açıldıktan sonra htmx ile yüklenir). Grafikler `/sites/{id}/metrics` JSON'undan uPlot ile (`site-dashboard.js`).
* Daemon: `SiteMetrics` (örnekleyicinin site başına geçmişi; silinen sitenin geçmişi atılır) ve `SiteStats` (site kullanıcısı olarak `du -sb`; MariaDB `information_schema`, PostgreSQL `pg_database_size`; 120 sn önbellek). Yalnızca `site_id` taşır.
* Settings sekmesinde SFTP kartı yoktur (SSH/FTP sekmesinde durur). Redis bağlantı bilgileri `acp-infobox` bilgi kutusundadır.

### Root girişi (isteğe bağlı, önerilmez)

* *Admin Area → Security → Sunucunun root girişiyle oturum aç*. Ayar `settings.root_login` (`on`; yoksa kapalı). Açıp kapatmak yönetici parolasını (ve iki adımlıysa kodu) yeniden ister; denetim kaydı `root_login.on/off`.
* IPC: `VerifyRootLogin { password: RootPassword }` → `RootLogin { valid }`. `RootPassword` kontrol karakteri ve 256 bayt üstünü reddeder, `Debug` çıktısı gizlidir. Daemon ayar kapalıysa hiçbir şey çalıştırmaz; açıksa `/usr/sbin/unix_chkpwd root` komutuna parolayı stdin'den (NUL'la biten) verir, komut satırına asla koymaz. Parola ne saklanır ne loglanır.
* Daemon tarafında ek hız sınırı: 60 saniyede 5 yanlış denemeden sonra (tüm istemciler birlikte) kontrol yapılmadan `valid: false` döner; ele geçirilmiş bir web süreci root parolasını tam hızla deneyemez.
* Web: kullanıcı adı `root`, seçenek açık ve `root` adlı panel hesabı kendi parolasını korumuyorsa giriş daemon'a sorulur; doğruysa `root` adlı Admin hesabı ilk girişte açılır. Parola hash'i `!` olarak saklanır (geçerli hash değil: hiçbir panel parolası eşleşmez). Kendi parolası olan bir `root` hesabı varsa o eskisi gibi çalışır. Başka bir rolde `root` hesabı reddedilir. Ayar kapatılınca bu hesabın oturumları silinir.
* Testler: `dispatch::rootlogin::tests` (ayar kapalı, stdin, hız sınırı, tip), `tests/root_login.rs` (kapalıyken daemon'a sorulmaz, açma parola ister, giriş, kapatınca oturum biter, kendi parolalı `root` hesabı), `tests/roles.rs` (Site Manager 403).

**CLAUDE.md notu:** Depoda olmadığı için burada: panelin "yalnızca 127.0.0.1" kuralı alan adı verilene kadar `0.0.0.0` olarak değişti (1.0.1); İstisna 3'e `VerifyRootLogin` (tipli `RootPassword`, yalnızca root girişi açıkken) ve `/setup` ilk yönetici sayfası eklenmelidir.

**Gerçek ortamda denenecekler (8):** `/usr/sbin/unix_chkpwd root` ile root parolasının doğrulanması (Ubuntu 24.04'te kökte parolası olmayan hesaplar için çalışmaz), `/setup` sayfasının ilk açılışı, site gösterge panelinde disk ve veritabanı boyutları.

## Aşama 9: Hata düzeltmeleri, veritabanı yöneticisi, roller ve izinler (v1.0.3)

### Küçük düzeltmeler

* `htmx.min.js` içindeki `window.onpopstate.bind(window)` `try/catch` içine alındı (Firefox eklentisi `onpopstate`'e bind'sız nesne atıyordu). Yama `assets/VENDORED.md`'de kayıtlıdır.
* Site silinince durum yoklaması `hx-redirect: /sites` döner (404 yerine).
* `htdocs/<alan-adı>` proje klasörü dosya yöneticisinde silinemez ve yeniden adlandırılamaz (`FilePath::is_project_folder`, daemon `is_project_dir`); içindekiler serbesttir.
* Veritabanları: listede kullanıcı ve sunucu, oluştururken ve yenilerken kendi parolanı verme (`dbauth::credential_for`, 12–64 karakter, boşsa üretilir). Kullanıcı adı hâlâ veritabanı adıyla aynıdır.

### Veritabanı yöneticisi (Adminer)

* *Admin Area → Database engines → Database manager* açıp kapatır. IPC `SetDbManager { enabled }` (yalnızca bu bayrak taşır). Ayar `settings.db_manager` (`on`).
* Daemon `acpalius-dbadmin` sistem kullanıcısıyla `acpalius-dbadmin.service` unit'ini kurar (`templates/systemd/dbadmin.service`): PHP'nin yerleşik sunucusu `0.0.0.0:8871`, `ProtectSystem=strict`, boş yetenek kümesi, `MemoryMax=256M`. Sitelere hiçbir erişimi yoktur; kendi kullanıcısı ve parolasıyla giren veritabanı kullanıcısı yalnızca kendi gördüğünü görür.
* `crates/acpalius-daemon/dbadmin/adminer.php` Adminer 6.3.2'nin değişmemiş tek dosyasıdır (`include_str!`, SHA-256 testle sabitlenir, `.gitattributes` `-text`). `public/index.php` bizim önsayfamızdır: `server` yalnızca `localhost`, `pgsql` yalnızca `127.0.0.1[:5432]` olabilir; başka sürücü ve sunucu 403. Adminer web kökünün dışındadır.
* Port 8871 yalnızca açıkken güvenlik duvarına eklenir (`with_panel_port`); `rebuild-all` da `restore_db_manager` ile yeniden kurar.
* Siteler → Veritabanları sekmesinde yönetici açıkken her satırda "Veritabanı yöneticisini aç" bağlantısı vardır; sunucu/kullanıcı/veritabanı adı önceden doldurulur, parola yazılır. Bağlantı, panelin tarayıcıda kullanılan ana makine adını (yalnızca düz ad/adres karakterleri) ve 8871'i kullanır.
* **Uyarı:** HTTPS yoktur; parola panele HTTPS'li alan adı verilene kadar şifrelenmeden gider. Kullanılmadığında kapatılmalıdır. Testler: `dispatch::dbmanager::tests`, `tests/db_manager.rs`.

### Roller ve izinler

* Migration `0018_roles.sql`: `roles(id, name, sites_view, sites_edit)` ve `user_roles(user_id, role_id)`. Yerleşik Admin ve Site Manager `users.role` üzerinde kalır; özel roller yalnızca Site Manager'a **ek** verir ve izinler birleştirilir (`Permissions`).
* İzinler: `sites_view` (tüm siteleri aç ve oku) ve `sites_edit` (tüm siteleri atanmış gibi değiştir; görmeyi de içerir). Sunucu sayfaları (kullanıcılar, güvenlik, ayarlar, yedekler, motorlar), vhost düzenleyicisi ve API anahtarları hiçbir rolle açılmaz.
* Zorlama tek yerde, `auth/session.rs` `CurrentUser` çıkarıcısındadır: yalnızca okuyan rol GET/HEAD ile ve `VIEW_AREAS` içindeki bölümleri açar; dosya yöneticisi, günlükler ve SSH anahtarları (parola içerebilir) kapalıdır. Kendi sitesi her zaman kendisinindir.
* Yönetim: *Admin Area → Roles and permissions* (`/admin/roles`). Rolü oluşturmak, kaydetmek (ad, izinler, üyeler) ve silmek yöneticinin kendi parolasını (ve 2FA kodunu) ister; denetim kaydı `role.create`, `role.save`, `role.delete`. Rol yalnızca Site Manager hesaplarına verilebilir; Admin'e verilmez.
* Bilinen sınır: yalnızca okuyan kullanıcıda düzenleme düğmeleri gizlenmez; basılırsa 403 gelir. Arayüzü rol izinlerine göre sadeleştirmek sonraya kaldı. Testler: `db::roles::tests`, `tests/custom_roles.rs`, `tests/roles.rs` (Site Manager `/admin/roles*` için 403).

## Aşama 10: FTP, ayrı veritabanı kullanıcısı, phpMyAdmin seçimi, panel SSL düğmesi (v1.0.4)

- **Düz FTP (Pure-FTPd, sanal kullanıcı).** `CLAUDE.md` "parolalı FTP kapsam dışı" diyordu; kullanıcı istedi, kapsama alındı. SFTP anahtarlı olarak kalır. Admin Settings → "FTP sunucusu" kartı sunucuyu açar/kapatır (`SetFtp { enabled, require_tls }`, durum `settings` tablosunda `ftp` ve `ftp_tls`). Varsayılan TLS zorunludur; kapatılırsa düz FTP'ye izin verilir (kartta uyarı var).
- **Hesap = ad + parola + klasör.** Ad `<site_user>_<ek>` (ek `[a-z][a-z0-9]{0,15}`), klasör `htdocs/<domain>` altında göreceli (`FtpFolder`: en çok 8 düzey, başında nokta yok, yalnızca `[A-Za-z0-9._-]`). Boş klasör = projenin tamamı. Site başına en çok 20 hesap. Tablo: `site_ftp_accounts` (migration 0020).
- **Daemon.** `pureftpd.passwd` her seferinde `state.db`'den baştan üretilir (0600), `pure-pw mkdb` ile indekslenir. Hesap sitenin kendi uid/gid'iyle çalışır (Linux hesabı ve kabuk yok). Klasör `runuser -u <site_user> -- mkdir -p` ile oluşturulur ve `realpath -e` çıktısı yolun kendisine eşit olmalıdır (bağ ile dışarı çıkılamaz). Askıdaki/silinmiş site ve duraklatılmış hesap yazılmaz. Parola yalnızca `$6$` sha-crypt özeti olarak durur (`FtpHash`). Güvenlik duvarında 21 ve pasif 40000-40049 yalnızca FTP açıkken açılır. Kimlik doğrulama yalnızca PureDB; sistem/PAM kapalı.
- **Arayüz.** Site → SSH/FTP sekmesinde "FTP hesapları" kartı: ekle (parola boşsa üretilir ve bir kez gösterilir), yeni parola, duraklat/sürdür, sil. Yetki: Admin ve ilgili sitenin Site Manager'ı (`ftp` MANAGER_AREAS'ta, VIEW_AREAS'ta değil). Denetim: `ftp.create`, `ftp.password`, `ftp.toggle`, `ftp.delete`, `ftp.server`.
- **Kurulum.** `--with-ftp` (`dev-setup-ubuntu.sh`) ve `--without-ftp` (`install-server.sh`); paket kurulunca kendi varsayılanlarıyla başlayan sunucu FTP kapalıysa durdurulur.
- **Veritabanı kullanıcısı artık ada bağlı değil.** `databases.db_user` ayrı seçilir (boşsa veritabanı adı); `(engine, db_user)` benzersizdir (migration 0019).
- **Veritabanı yöneticisi seçimi.** Admin Adminer ya da phpMyAdmin seçer (`SetDbManager { enabled, tool }`). phpMyAdmin 5.2.3 yalnızca PHP 8.3'te ve yalnızca MariaDB'de çalışır; kurulum betiği sabit SHA-256 ile indirir. Motorun tüm veritabanları için `ResetDbAdmin`: daemon `acpalius_admin` hesabını açar, parolayı bir kez gösterir, saklamaz; yönetici parolasını (ve 2FA) yeniden girmelidir.
- **Panel alan adı tek tık SSL.** Settings → Panel Access: alan adı DNS ile bu sunucuyu gösteriyorsa panel ona geçer ve Let's Encrypt alınır. Elle ayar "gelişmiş" bölümüne taşındı. Let's Encrypt deneme sunucuları ayarı da "gelişmiş"te: gerçek sunucuların haftalık sınırlarına takılmadan kurulumu denemek içindir, tarayıcılar sertifikasına güvenmez.
- **Gerçek sunucuda denenecek:** Pure-FTPd'nin `$6$` özetini kabul etmesi, TLS ile FileZilla girişi, pasif port aralığı (sağlayıcı güvenlik duvarı), klasör kısıtının sızdırmaması, phpMyAdmin girişi.
- **Test durumu:** fmt, clippy ve tüm testler temiz (WSL). FTP için yeni birim testi yazılmadı; gerçek sunucuda denenmedi.

## Aşama 11: Küçük düzeltmeler, önbellek kartı, üst menü, arama ve site türleri (v1.0.5)

- **Son işlem kartı** yalnızca iş sürerken ya da başarısızken görünür (`Task::needs_attention`). Bir kez parola gösteren sayfa (`keep_task`) kartın `?keep=1` ile yoklamasını sağlar; iş bitince sayfa kendini yenilemez (yenileme POST'u yeniden gönderiyordu).
- **Parola kuralı yok.** `CHOSEN_LENGTH` 1-128, yalnızca denetim karakterleri reddedilir. Güç yüzdesi tarayıcıda `ui.js` içinde hesaplanır; hiçbir şeyi engellemez.
- **Önbellek** `site/cache.html` tek kart: Redis ve Varnish ayrı anahtar; açık olanın yanında "Bağlantı bilgileri" düğmesi pencere açar. Ayarlar sekmesi de aynı kartı içerir.
- **Sayfa genişliği** `--container-max: clamp(1200px, 92vw, 1920px)`; `dl`/`dd` tarayıcı girintisi sıfırlandı.
- **Arama** (`ui/search.rs`, `GET /search`): site alan adları, hesaplar (yalnızca Admin) ve sayfa metinleri. Sayfa metinleri şablonlardan (`include_str!`) ve çeviri tablosundan (`Texts::lookup`) çıkarılır, ayrı bir liste tutulmaz. Siteye ait sekmeler, aramanın yapıldığı sitede (htmx `HX-Current-URL`) ya da kişinin ilk sitesinde sunulur. Hesabın açamayacağı yerler gösterilmez (`session::area_open`, istek korumasıyla aynı kural). Yeni bir sayfa eklenirse `ENTRIES` listesine yazılmalıdır.
- **Test durumu:** fmt, clippy ve tüm testler temiz (WSL). Gerçek sunucuda denenmedi.
- **Site türleri** (`SiteKind`: `Php`, `Wordpress`, `Static`, `Proxy(ProxyUpstream)`; `migrations/0021_site_kinds.sql`). Tür siteyi oluştururken seçilir ve değişmez. Node.js ve Python `CLAUDE.md`'de kapsam dışı olduğundan yok.
  - Her türün OpenResty şablonu var: `wordpress.conf` ve `static.conf` `site.conf`'u `deny`/`front`/`php` bloklarıyla genişletir, `proxy.conf` bağımsızdır. `templates/openresty/README.md` (EN/TR) başka CMS'lerin (Drupal, Joomla) aynı yoldan eklenmesi için anlatır.
  - Statik site ve vekil PHP-FPM havuzu/servisi kurmaz (`SiteKind::runs_php`); kafes yine hesabı, klasörü ve kotayı açar. Bu türlerde Veritabanı, Önbellek ve Cron sekmeleri gizlidir ve o rotalar 404 verir. İzleme, `control` ve PHP yeniden başlatma listeleri de yalnızca PHP türlerini içerir.
  - **Vekili yalnızca Admin açar** (SSRF ve DNS yeniden bağlama riski). `ProxyUpstream` yalnızca `http(s)://sunucu[:port]` kabul eder; loopback, link-local, belirsiz/çok noktaya adres, `localhost`, köşeli parantez, yol, kullanıcı bilgisi ve tek etiketli ad reddedilir. Kalan risk: adı loopback'e çözülen bir alan adı doğrulamada yakalanmaz.
  - **WordPress** siteyi oluşturma formundan değil, panelden sonra kurulur (`InstallWordpress`, İstisna 3'e eklenmeli): yönetici parolası saklanmaz, yalnızca bu isteğin içinde gider; boş bırakılırsa üretilir ve cevapta bir kez gösterilir. Daemon `s<id>_wp` veritabanını açar/yeniler, sonra WP-CLI'yı `runuser -u <site_user>` ile çalıştırır (`core download`, `config create`, `core install`/`multisite-install`); iki parola da standart girdiden gider. WP-CLI `install-server.sh` içinde sabit sürüm ve SHA-256 ile `/usr/local/bin/wp-cli.phar` olarak kurulur. Başarısızlıkta hangi adımın düştüğü söylenir, WP-CLI çıktısı günlüğe gider.
  - Yeni sitede site kullanıcı parolası sorulmaz: site hesapları parolasız ve `nologin`'dir (yalnızca SSH anahtarı ve FTP).
  - Testler: `tests/site_types.rs` (web), `dispatch/wordpress.rs` ve `webserver/tests.rs` (daemon).
- **SSH giriş karşılaması** (`templates/motd/00-acpalius`, kurulumda `/etc/update-motd.d/00-acpalius` olur): afiş, panel adresi (panele alan adı verilmişse `https://<alan adı>`, yoksa `http://<ip>:8870`; `state.db`'deki `panel_domain` ayarı her girişte okunur), komutlar ve sunucu durumu. Betik Ubuntu'nun diğer `update-motd.d` parçalarının çalıştırma iznini kaldırır (yeniden kurulumda yine kaldırılır; paket güncellemesi bir parçayı geri açarsa kurulum betiğini yeniden çalıştırmak yeter). Eski `/etc/profile.d/acpalius-welcome.sh` silinir.
- **Cloudflare IPv4:** `dns.rs` ve `outbound.rs` Cloudflare istemcilerini `local_address(0.0.0.0)` ile IPv4'e bağlar. Token'a IP kısıtı koyan kullanıcının listesi çoğunlukla yalnızca IPv4 içerir; Cloudflare kısıtı bağlantının adresine göre denetler. Henüz yapılmadı: hata mesajında Cloudflare'in verdiği sebebi göstermek.

## Aşama 12: Tek tıkla veritabanı girişi, yalnızca Cloudflare trafiği (v1.0.7)

- **Veritabanı düğmesi:** `OpenDbManager { site_id, database_id }` isteği. Daemon veritabanına bağlı `acpm_<id>` yönetici kullanıcısını açar veya parolasını yeniler (MariaDB: `CREATE OR REPLACE USER` + yalnızca o veritabanına yetki; PostgreSQL: veritabanı sahibi rolün üyesi), `/run/acpalius-dbadmin/<32 hex>.json` içine 120 saniyelik tek kullanımlık bir dosya yazar ve belirteci döner. Panel `…/acp-login.php?t=<belirteç>` adresine yönlendirir; sayfa dosyayı `rename` ile alır (ikinci kullanım 403) ve aracın kendi giriş formunu doldurur. Parola `state.db`'ye yazılmaz. Veritabanı silinince `acpm_<id>` de silinir.
- **Dosya yöneticisi:** düzenleyicide Kapat düğmesi `btn-danger`; listede Düzenle düğmesi yok.
- **Cloudflare 403:** `DnsProblem::Permission` (`dns_permission`) — 401 token tanınmadı, 403 izin eksik veya IP süzgeci.
- **Yalnızca Cloudflare trafiği:** `sites.cloudflare_only` (migration 0022). Vhost dosyasının başına `geo $realip_remote_addr $acpalius_cf_<id>` bloğu, sunucu bloğuna `set_real_ip_from` + `real_ip_header CF-Connecting-IP` + 403 kuralı konur; `/.well-known/acme-challenge/` hariç. Adres listesi `acpalius-core/src/cloudflare_ips.rs` içinde gömülüdür, canlı yenilenmez; değişirse yeni sürümle gelir.

## Aşama 13: acpalius-cli update, yedekleme, zararlı yazılım taraması, PHP sürümleri (v1.0.8)

- **`acpalius-cli update`:** kurulumdaki seçenekler `/etc/acpalius/install.args` içinde tutulur; komut betiği aynı seçeneklerle yeniden çalıştırır. Yeni sitelerin varsayılan `index.html`'i `templates/site/welcome.html` (logo gömülü, `welcome-logo.b64`).
- **Yedekleme** (`acpalius-core/src/backup.rs`, `db/backup.rs`, `acpalius-daemon/src/backup.rs`, migration 0023):
  - restic; site başına her yer (yerel klasör, S3, R2) ayrı depo (`site_<id>`). Depo parolası `secret.key`'den HMAC ile türetilir, saklanmaz; **`secret.key` yedeklenmezse uzak yedekler açılamaz**. Erişim anahtarları restic'e ortam değişkeniyle gider (günlüğe, sayfaya, denetim kaydına, süreç listesine girmez).
  - Dosyalar `runuser -u <kullanıcı> -- tar --acls` ile (site kullanıcısı olarak), veritabanları `mariadb-dump` / `pg_dump` ile yedeklenir ve `restic backup --stdin-from-command` ile akıtılır. `nice -n 19 ionice -c 3`, `GOMAXPROCS=2`.
  - İlke: sıklık (günlük/haftalık/aylık), kapsam (hepsi/dosyalar/veritabanları), yer, saklanacak sayı (admin üst sınırı `max_keep`), saat aralığı (varsayılan 02-06). Zamanlayıcı dakikada bir bakar; disk acil durumunda yedek almaz. `restic forget --prune` ile en eskiler silinir; geri yükleme öncesi güvenlik kopyaları ayrı sayılır (`SAFETY_KEEP = 2`).
  - Geri yükleme: önce güvenlik kopyası, sonra `<proje>.acp-restore` / `.acp-old` ile takas (site kullanıcısı olarak). İndirme `/var/lib/acpalius-backup-downloads/<24 hex>/` içinde hazırlanır, 60 dakika sonra silinir, web sunar.
  - Ayrı kuyruk `backup_tasks`; daemon'da `work_backups`. Site silinince uzak veri silinmez. IPC: `SetBackupSettings`, `TestBackupTarget` (**CLAUDE.md İstisna 3'e eklenmeli**).
- **Zararlı yazılım taraması** (`malware.rs` çekirdek/daemon, `db/malware.rs`, migration 0024): LMD `maldet` root olarak, yalnızca rapor (`quarantine_hits=0,quarantine_clean=0,email_alert=0`), `nice`+`ionice`. Klasör önce `runuser -u <kullanıcı> -- find <yol> -maxdepth 0 -type d` ile denetlenir. Kipler: tümü / son N gün (`--scan-recent`, 0-30) / tek klasör. Kuyruk `malware_scans` (web yazar, daemon sonucu yazar). Gece taraması yalnızca admin (`malware_schedule`, saat; günde bir; öncesinde `--update-sigs`). Site kullanıcısı yalnızca kendi sitesini elle tarar. **CLAUDE.md sapması:** root tarayıcı site dizinlerini okur ("root site dizinine inmez" kuralının tek istisnası; yalnızca rapor ve klasör denetimiyle hafifletildi). Kurulum: `--with-maldet` / `--without-maldet`; LMD'nin kendi cron'u ve servisi kapatılır.
- **PHP sürümleri 7.0-8.5** (`PhpVersion` 11 değer; migration 0025 `sites.php_version` CHECK'ini sütun değişimiyle kaldırır, tablo yeniden kurulmaz çünkü `DROP TABLE` ON DELETE CASCADE'i tetiklerdi):
  - Admin sayfası: Admin Area → Settings → PHP. Kur / Aç-Kapat / Kaldır. Kuyruk `php_tasks` (web yazar, daemon `php_versions.rs` çalıştırır, bir seferde bir görev). Kurulum: `add-apt-repository ppa:ondrej/php` (yoksa), `apt-get update`, `php<v>-fpm/-cli/-common`, sonra yaygın modüller (önce hepsi birden, olmazsa tek tek; olmayan paket atlanır), paylaşılan `php<v>-fpm` servisi kapatılır, ionCube, modül durumu kaydı. Kaldırma: `apt-get purge ^php<v>\.-`, `/etc/php/<v>` silinir.
  - Açık/kapalı durumu `settings.php_inactive`; kurulu liste `settings.php_installed` (daemon yazar; yoksa dosya sistemi). Sitelerin kullandığı sürüm kapatılamaz ve kaldırılamaz (web ve daemon ikisi de denetler). 8.3 altı "güvenlik güncellemesi yok" diye işaretlenir.
  - **ionCube her sürümle gelir, kapalıdır:** `/usr/local/lib/acpalius-ioncube/` (HTTPS ile ionCube'dan, bir kez), `mods-available/ioncube.ini` (`priority=00`); bağlantı yalnızca admin açınca kurulur. Yükleyicisi olmayan sürümde (ör. en yeni) modül yoktur. İndirmenin ayrı sağlama toplamı yok. Daemon açılışta eksik olan sürümlere tamamlar.
  - **Tüm modüller** (`PhpExtension` artık doğrulanmış ad: `^[a-z][a-z0-9_]{0,31}$`) `mods-available/*.ini` içinden listelenir; `phpenmod`/`phpdismod -s fpm` ile açılıp kapatılır, `php-fpm -t` hata verirse geri alınır. Ayarlar `PhpServerSettings.modules` (ad → açık/kapalı); eski `enabled_extensions` bir kez okunur.
  - Önbellek sekmesi menüden kalktı (kart yalnızca Ayarlar'da). Email Routing kaldırıldı.
  - **CLAUDE.md:** "PHP 7.x için varsayılan destek yok" kuralı korunur (varsayılan yalnızca 8.3-8.5); 7.x-8.2 admin tercihiyle isteğe bağlıdır. İstisna 3'e `PhpExtension` adı, panelin PHP sürümü kuyruğu eklenmeli.
- **Gerçek sunucuda denenecek:** restic ile gerçek S3/R2, geri yükleme takası, `tar --acls`, `pg_dump`/`mariadb-dump`; LMD kurulumu ve taraması; PPA'dan eski PHP sürümlerinin kurulumu (7.0-7.4 Ubuntu 24.04'te PPA'dan gelir), modül paketlerinin adları, ionCube indirmesi, `phpenmod` önceliği.

## Aşama 14: imzalı sürümler ve güncelleme (v1.1.0)

- `.github/workflows/release.yml`: `vX.Y.Z` etiketi amd64 ve arm64 için derler, `SHA256SUMS`'ı ed25519 ile imzalar (`ACPALIUS_SIGNING_KEY` sırrı). Anahtarı depo sahibi `scripts/release-key.sh` ile bir kez üretir; açık yarısı `install-server.sh` içindeki `RELEASE_KEY`'e yazılır. Anahtar yoksa her şey eskisi gibi kaynaktan derlenir.
- Kurulum betiği imzayı ve özeti denetlemeden indirilen hiçbir şeyi çalıştırmaz; eski sürümü `--allow-downgrade` olmadan reddeder. Başka anahtara güvenmek yalnızca sunucuda root'un işidir: `/etc/acpalius/release.pub`.
- Geri alma `scripts/install.sh` içinde: eski ikililer, birimler ve `state.db` `/var/lib/acpalius-previous/` altında tutulur; yeni sürüm açılmazsa geri konur.
- Panelden güncelleme: web yalnızca `Update {status|check|start}` gönderir. Daemon `systemd-run --unit=acpalius-update` ile `acpalius-cli update` başlatır. Web indirilen dosyaya hiç dokunmaz, bu yüzden ikinci bir doğrulamaya gerek yoktur.

## 1.3 notları

- **Güncelleme ilerlemesi:** Admin → Update sayfası `journal`daki `==>` adımlarından aşama ve yüzde çıkarır (`ui/admin/update_progress.rs`). Güncelleme birimi en fazla 90 dakika çalışır (`RuntimeMaxSec`); `scripts/install.sh` erken çıkışta da eski sürümü geri koyar.
- **Panel adresi:** girilen alan adının A/AAAA kayıtları sunucu adresleriyle karşılaştırılır (`core/src/pointing.rs`, `web/src/dnscheck.rs`). "SSL al" tek adımdır (`SecurePanel`): sertifika alınamazsa eski erişim geri gelir.
- **Panel TLS:** alan adı yokken `web/src/tls.rs` `/etc/acpalius/panel-tls` ile HTTPS sunar.
- **Zararlı yazılım taraması** `systemd-run` kum havuzunda çalışır: yalnızca taranan site salt okunur görünür, ağ ve aygıtlar kapalıdır.
- **FTP** TLS zorunluyken veri kanalı da şifrelidir. EOL PHP sürümleri seçimde uyarı gösterir.
- **Uygulama mağazası** (`daemon/src/dispatch/apps.rs`, IPC `InstallApp`): boş, etkin, PHP 8.3+ bir PHP sitesine Joomla, Drupal, Laravel veya Symfony. Her adım site kullanıcısı olarak, argüman dizisiyle; parolalar stdin'den. Joomla arşivi ve Composer SHA-256 ile sabitlidir; diğerleri Packagist'ten tek bir ana sürüme bağlı gelir. Başarısız kurulum kopyaladığı dosyaları geri alır. SMF, MyBB ve ProcessWire yoktur: yalnızca web sihirbazı sunarlar, açık sihirbaz bırakmadan kurulamazlar.
- Salt okunur rolde site sayfalarındaki formlar gizlenir (`.acp-readonly`); yetki denetimi sunucuda aynen kalır.

## 1.1.0 notları

- Arayüz: tek beyaz sol menü (`parts/admin_menu.html`), renkler yalnızca `assets/tokens.css` içinde (açık mavi palet, sarı ana düğme; marka kırmızısı yalnızca logo ve altıgen işaretler).
- `acpalius-cli import`: siteyi panel yolundan açar; dosyalar site kullanıcısı olarak açılır, SQL dökümü yalnızca o veritabanının kullanıcısıyla (`--local-infile=0`) yüklenir.
- IPC `WordpressUpdate { site_id }`: önce `wp db export`, sonra çekirdek, eklenti ve tema güncellemesi (site kullanıcısı olarak).
