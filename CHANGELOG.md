# Changelog · Değişiklik günlüğü

All notable changes. English first, Türkçe below each entry.

## [Unreleased]

## [1.4.25] - 2027-01-02

### Added · Eklenenler

- Cron jobs have a Simple mode: paste a `php`, `curl` or `wget` line and it becomes a task. Web requests with headers are a new task type.
  Zamanlanmış görevlerde Basit kip: `php`, `curl` ya da `wget` satırını yapıştırın, görev olsun. Başlıklı web istekleri yeni bir görev türü.
- A site's logs can be cleared.
  Site günlükleri silinebilir.
- Server health lists the server, processor, memory and disk details, and can check the IP address against blocklists.
  Sunucu sağlığı; sunucu, işlemci, bellek ve disk bilgilerini gösterir, IP adresini kara listelerde denetleyebilir.
- CrowdSec's firewall bouncer is installed, so banned addresses are now blocked, not only listed. Updating an existing server adds it too.
  CrowdSec'in güvenlik duvarı bileşeni kurulur; engellenen adresler artık yalnızca listelenmez, gerçekten engellenir. Mevcut sunucu güncellenince de eklenir.
- PostgreSQL and Varnish can be installed with one click under Admin Area → Components → Service settings.
  PostgreSQL ve Varnish, Yönetim Alanı → Bileşenler → Servis ayarları altından tek tıkla kurulabilir.
- A refused cron paste names the line that is wrong.
  Reddedilen cron yapıştırmasında hatalı satırın numarası yazılır.

### Changed · Değişenler

- The SSH/FTP tab is simpler.
  SSH/FTP sekmesi sadeleşti.
- On the Vhost tab the editor comes first; ready-made settings open in a window.
  Vhost sekmesinde önce editör gelir; hazır ayarlar pencerede açılır.
- "Open the database manager" signs in without asking again.
  "Veritabanı yöneticisini aç" ikinci kez sormadan girer.
- FTP always requires TLS. The switch that allowed plain FTP is gone: a server that had it off now refuses unencrypted sign-ins.
  FTP her zaman TLS ister. Düz FTP'ye izin veren anahtar kaldırıldı: onu kapatmış bir sunucu artık şifresiz girişi reddeder.
- Varnish runs only while a site uses it.
  Varnish yalnızca bir site kullanırken çalışır.
- A new installation no longer includes PostgreSQL and Varnish (`--with-postgresql`, `--with-varnish` or `--all` add them). Existing servers keep theirs.
  Yeni kurulum artık PostgreSQL ve Varnish içermez (`--with-postgresql`, `--with-varnish` ya da `--all` ekler). Mevcut sunucularda olanlar kalır.

### Fixed · Düzeltilenler

- Cron jobs refused `bin/console` and full paths.
  Zamanlanmış görevler `bin/console` ve tam yolları reddediyordu.

## [1.4.24] - 2027-01-01

### Added · Eklenenler

- A Server health page: processor, memory, swap and disk now, graphs, busiest sites and system services.
  Sunucu sağlığı sayfası: anlık işlemci, bellek, takas alanı ve disk, grafikler, en çok kaynak kullanan siteler ve sistem servisleri.
- The bell opens the last 5 events in place.
  Zil, son 5 olayı olduğu yerde açar.

### Changed · Değişenler

- The old "Server health" list of missing settings is now "Server setup"; "Database engines" is now "Databases".
  Eksik ayar listesi olan eski "Sunucu sağlığı" artık "Sunucu kurulumu"; "Veritabanı motorları" artık "Veritabanları".
- Updates has two tabs (ACpalius, services and packages) with release notes inside; it is reached from an icon at the bottom of the menu and from Tools.
  Güncelleme sayfası iki sekmeli (ACpalius, servisler ve paketler), sürüm notları içinde; menünün altındaki simgeden ve Araçlar'dan açılır.

### Fixed · Düzeltilenler

- No "502 Bad Gateway" notice while the panel restarts during its own update (from the update after this one).
  Panel kendini güncellerken yeniden başladığında "502 Bad Gateway" uyarısı çıkmaz (bu sürümden sonraki güncellemeden itibaren).
- Chart values under the graphs stay on one line and no longer run out of the card.
  Grafik altındaki değerler tek satırda kalır, kutudan taşmaz.

## [1.4.23] - 2027-01-01

### Added · Eklenenler

- Application choices CPalius, WHMCS and OpenCart, each with its own web server rules (not installers).
  Uygulama seçeneklerine CPalius, WHMCS ve OpenCart eklendi; her birinin kendi web sunucusu kuralı var (kurulum aracı değil).
- A daily malware scan can be switched on for one site, in the new-site window or on its Security tab.
  Tek bir site için günlük zararlı yazılım taraması, yeni site penceresinden ya da Güvenlik sekmesinden açılabilir.

### Changed · Değişenler

- "Plain PHP" is now "Pure PHP". The site user is filled in from the domain without `www.`.
  "Düz PHP" artık "Saf PHP". Site kullanıcısı alan adından `www.` atılarak doldurulur.

### Fixed · Düzeltilenler

- "Open the database manager" no longer sends you to the admin page after the manager has switched itself off; it starts again with the chosen tool.
  Veritabanı yöneticisi kendiliğinden kapandıktan sonra "Veritabanı yöneticisini aç" artık yönetim sayfasına atmıyor; seçili araçla yeniden açılıyor.
- The values under the charts stay on one line.
  Grafiklerin altındaki değerler tek satırda duruyor.

## [1.4.22] - 2027-01-01

### Changed · Değişenler

- Memcached is on by default (64 MB) for new and existing PHP sites. Sites of an account with a memory ceiling are left as they are.
  Memcached yeni ve mevcut PHP sitelerinde varsayılan olarak açık (64 MB). Hesabında bellek tavanı olan siteler olduğu gibi kalır.

## [1.4.21] - 2027-01-01

### Added · Eklenenler

- Static HTML cache for PHP sites: pages are kept for up to a year and served without running PHP, with excluded paths, a "warm cache" button that reads the sitemap, and visitors with a session cookie bypassing it.
  PHP siteleri için statik HTML önbellek: sayfalar bir yıla kadar saklanır ve PHP çalışmadan sunulur; hariç tutulacak yollar, site haritasını okuyan "önbelleği ısıt" düğmesi vardır, oturum çerezi olan ziyaretçiler önbelleğe girmez.
- File manager import: the server downloads a file from an HTTP or FTP address straight into a site folder, with progress, cancel, optional unpacking and a malware scan.
  Dosya yöneticisinde içe aktarma: sunucu, HTTP veya FTP adresindeki dosyayı doğrudan site klasörüne indirir; ilerleme, iptal, isteğe bağlı arşiv açma ve zararlı yazılım taraması vardır.
- Memcached per site, over a private socket, on the site's Cache tab.
  Siteye özel Memcached, sitenin Önbellek sekmesinde, özel soket üzerinden.
- Varnish answers status checks on `127.0.0.1:6081`; requests there never reach a site.
  Varnish `127.0.0.1:6081` üzerinden durum denetimine yanıt verir; bu porttan gelen istek hiçbir siteye ulaşmaz.

### Changed · Değişenler

- Update and server-move logs are no longer shown when the page opens: they are listed as a history, each entry opens in a window and can be downloaded or deleted.
  Güncelleme ve sunucu taşıma günlükleri sayfa açılınca gösterilmiyor: geçmiş listesinde duruyor, her kayıt pencerede açılıyor, indirilebiliyor ve silinebiliyor.
- Caching has its own tab again on a site, instead of sitting under Settings.
  Önbellek yine sitede kendi sekmesinde; Ayarlar'ın altından çıkarıldı.
- Every page but the dashboard is one surface instead of separate boxes.
  Gösterge paneli dışındaki her sayfa ayrı kutular yerine tek bir yüzeyde.
- The side menu is grouped into Server and Management; Backups, Isolation and Updates have their own entries; "Instance" is now "Components".
  Yan menü Sunucu ve Yönetim olarak gruplandı; Yedekler, İzolasyon ve Güncellemeler kendi bağlantılarında; "Instance" artık "Bileşenler".
- Settings: the server name and the panel's domain and SSL are one form under Server identity, with a DNS check as you type.
  Ayarlar: sunucu adı ile panelin alan adı ve SSL'i Sunucu kimliği altında tek formda; ad yazılınca DNS denetlenir.
- Charts show the last reading instead of "--" and are refreshed every five minutes.
  Grafikler "--" yerine son okunan değeri gösterir ve beş dakikada bir yenilenir.

### Fixed · Düzeltilenler

- Several forms, the panel update among them, ran without asking for confirmation.
  Panel güncellemesi dahil bazı formlar onay sormadan çalışıyordu.
- The search box on the Users page did nothing.
  Kullanıcılar sayfasındaki arama kutusu çalışmıyordu.
- A Let's Encrypt order with `www` failed with a 404 while the site's www setting was off; ordering now makes the site answer `www`.
  Sitede www ayarı kapalıyken `www` içeren Let's Encrypt isteği 404 veriyordu; artık istek sırasında site `www`'yu yanıtlar.
- The database manager's help text said plain HTTP; it is served over HTTPS.
  Veritabanı yöneticisinin yardım metni düz HTTP diyordu; HTTPS üzerinden sunuluyor.

## [1.4.20] - 2027-01-01

### Added · Eklenenler

- The Databases tab is managed by user: a database takes more users (MariaDB), each with its own password and read/write or read-only access; click a name to change them.
  Veritabanları sekmesi kullanıcı yönetimi gibi çalışır: bir veritabanına birden çok kullanıcı eklenir (MariaDB), her birinin parolası ve okuma/yazma veya salt okunur yetkisi ayrıdır; değiştirmek için ada tıklayın.

### Fixed · Düzeltilenler

- Moving a server keeps database names, user names and passwords as they were, when the names are free on this server.
  Sunucu taşımada veritabanı adları, kullanıcı adları ve parolalar, bu sunucuda boştaysa aynen korunur.
- Let's Encrypt behind Cloudflare: a site without a certificate answers the proof on port 443 too, and a failed proof shows what Let's Encrypt reported. Cloudflare's "Full (strict)" mode still needs a connected Cloudflare account.
  Cloudflare arkasında Let's Encrypt: sertifikasız site doğrulamayı 443 portunda da yanıtlar; başarısız doğrulamada Let's Encrypt'in bildirdiği hata gösterilir. Cloudflare "Full (strict)" modu için yine bağlı bir Cloudflare hesabı gerekir.
- Misaligned tables, forms, tabs and empty card areas across the panel, on desktop and phone.
  Panelde masaüstü ve telefonda kayan tablo, form, sekme ve boş kart alanları düzeltildi.

## [1.4.19] - 2027-01-01

### Fixed · Düzeltilenler

- Moving from CloudPanel: when CloudPanel's database is busy it is waited for, and a failed read stops with an error instead of listing every site as having no database.
  CloudPanel'den taşıma: CloudPanel veritabanı meşgulse beklenir; okunamazsa her site veritabanısız görünmek yerine hata verilir.
- A Symfony site's `DATABASE_URL` (`.env.local`, `.env`) is pointed at its new database.
  Symfony sitelerinde `DATABASE_URL` (`.env.local`, `.env`) yeni veritabanına yönlendirilir.
- A CloudPanel move no longer reads `.htaccess`, which nginx never applied there.
  CloudPanel taşıması artık `.htaccess` okumuyor; orada nginx bu dosyayı hiç uygulamıyordu.
- A CloudPanel move reads only the ticked sites again, not all of them.
  CloudPanel taşıması, tüm siteleri değil yalnızca seçilenleri yeniden okur.
- `pam_unix` and systemd housekeeping lines are left out of the move log.
  `pam_unix` ve systemd iç satırları taşıma logunda gösterilmez.

## [1.4.18] - 2027-01-01

### Added · Eklenenler

- **Moving from cPanel and Plesk** (not yet tried on real servers): sites, MariaDB databases, customer accounts and FTP users (additional ones too), with their passwords unchanged, and the cron jobs that run a site's PHP; other cron lines are kept in a file.
  **cPanel ve Plesk'ten taşıma** (gerçek sunucularda henüz denenmedi): siteler, MariaDB veritabanları, müşteri hesapları ve FTP kullanıcıları (ek hesaplar dahil), parolaları değişmeden; sitenin PHP'sini çalıştıran cron görevleri de gelir, diğer satırlar bir dosyada saklanır.
- **`.htaccess` conversion** on every move: redirects and closed files become path rules; lines that are not understood are listed, not guessed.
  Her taşımada **`.htaccess` dönüştürme**: yönlendirme ve erişim engelleri klasör kuralı olur; anlaşılmayan satırlar tahmin edilmez, listelenir.

### Changed · Değişenler

- Move a server shows a progress bar while it connects and reads the old server.
  Sunucu taşıma, eski sunucuya bağlanırken ve okurken ilerleme çubuğu gösterir.
- Explanations across the panel sit behind a `?` button instead of on the page.
  Paneldeki açıklamalar sayfada değil, `?` düğmesinin arkasında.

### Fixed · Düzeltilenler

- A system update no longer raises a critical integrity alert about the temporary files `dpkg` leaves while it upgrades a package.
  Sistem güncellemesi, `dpkg`'nin paket yükseltirken bıraktığı geçici dosyalar için artık kritik bütünlük uyarısı vermiyor.
- Asking for the site list while the old server is still being read shows that reading instead of an error.
  Eski sunucu hâlâ okunurken site listesi istenirse hata yerine süren okuma gösterilir.
- Reading and moving a server signs in once over SSH instead of once for every file, so listing the sites is much faster.
  Sunucu okuma ve taşıma, her dosya için ayrı ayrı yerine SSH'ta bir kez giriş yapar; site listeleme çok daha hızlı.
- Move a server writes failed and slow commands into its log, shows the whole error, and a request the panel refuses is said on the page.
  Sunucu taşıma, başarısız ve yavaş komutları loga yazar, hatanın tamamını gösterir; panelin reddettiği istek sayfada söylenir.
- A long move log no longer outgrows the message between the panel and the daemon.
  Uzun taşıma logu artık panel ile daemon arasındaki mesaj sınırını aşmıyor.
- When the old server sends no SSH key, Move a server says why instead of showing a `debug1:` line.
  Eski sunucudan SSH anahtarı gelmediğinde sunucu taşıma, `debug1:` satırı yerine nedenini söylüyor.

## [1.4.17] - 2026-12-28

### Added · Eklenenler

- **Site owners are e-mailed about their own sites**: a certificate that could not be renewed or ends within 14 days, a disk or monthly transfer limit at 90% or reached, and files the nightly scan flags. It is sent in Turkish and English through the SMTP account set under notifications, to the site managers of that site. A site with no owner address is reported to the administrator as before. Server news still goes to the administrator only.
  **Site sahiplerine kendi siteleriyle ilgili e-posta gider**: yenilenemeyen veya 14 gün içinde bitecek sertifika, %90'a ulaşan ya da dolan disk veya aylık trafik kotası, gece taramasının işaretlediği dosyalar. Türkçe ve İngilizce olarak, bildirimlerde tanımlı SMTP hesabından o sitenin site yöneticilerine gönderilir. Sahibinin adresi olmayan site eskisi gibi yöneticiye bildirilir. Sunucu haberleri yalnızca yöneticiye gider.
- Each of these warnings is told once, not every round.
  Bu uyarıların her biri bir kez bildirilir, tekrar tekrar gönderilmez.

### Fixed · Düzeltilenler

- After an update, rebuilding the site configuration is a note on the Events page instead of a warning mail.
  Güncellemeden sonra site ayarlarının yeniden yazılması artık uyarı e-postası değil, Olaylar sayfasında bir bilgi notu.

## [1.4.16] - 2026-12-28

### Added · Eklenenler

- **`acpalius-cli uninstall`** takes ACpalius off a server: the panel, every site and database, and the packages the installer added. `--keep-data` removes only the panel.
  **`acpalius-cli uninstall`** ACpalius'u sunucudan kaldırır: panel, tüm siteler ve veritabanları, kurulumun eklediği paketler. `--keep-data` yalnızca paneli kaldırır.
- **Error pages** for 400 to 509, a page for a suspended site and one for a host name the server does not know, in English and Turkish. A site's own `error_page` lines still win.
  400 ile 509 arası **hata sayfaları**, askıdaki site sayfası ve sunucunun tanımadığı alan adı sayfası; Türkçe ve İngilizce. Sitenin kendi `error_page` satırları önceliklidir.

### Fixed · Düzeltilenler

- The nightly malware scan no longer reports a failure for a site with no file changed since the last one.
  Gece zararlı taraması, son taramadan beri dosyası değişmeyen site için artık hata bildirmiyor.

## [1.4.15] - 2026-12-25

Security release. Upgrade as soon as you can.
Güvenlik sürümü. En kısa sürede güncelleyin.

### Security · Güvenlik

- **Keeping one site away from the server and from other sites**: backups, restores, site copies, server moves, application installs, the database manager, FTP, cron, archive extraction and the file manager were hardened.
  **Bir siteyi sunucudan ve diğer sitelerden uzak tutma**: yedekleme, geri yükleme, site kopyalama, sunucu taşıma, uygulama kurulumu, veritabanı yöneticisi, FTP, cron, arşiv açma ve dosya yöneticisi sıkılaştırıldı.
- **Panel sign-in and accounts**: tighter rate limits, reauthentication for passkeys and API keys, and access that is taken back when an account is removed, demoted or reset.
  **Panel girişi ve hesaplar**: daha sıkı deneme sınırları, passkey ve API anahtarı için yeniden doğrulama; hesap silinince, yetkisi düşünce ya da parolası sıfırlanınca verilen erişimler geri alınıyor.
- **Suspension and limits** now apply in every case the audit found where they did not, and a single client can no longer exhaust the panel or the daemon.
  **Askıya alma ve sınırlar** denetimde uygulanmadığı görülen her durumda artık uygulanıyor; tek bir istemci paneli ya da daemon'u tüketemiyor.
- **Installer**: the log is readable by root only and never holds the password or setup token; Linux Malware Detect is installed from a pinned commit.
  **Kurulum betiği**: günlüğü yalnızca root okuyabiliyor, parola ve kurulum anahtarı içine yazılmıyor; Linux Malware Detect sabitlenmiş bir commit'ten kuruluyor.

### Changed · Değişenler

- Everybody signs in once again after the upgrade on a panel served over HTTPS.
  HTTPS üzerinden sunulan panelde güncellemeden sonra herkes bir kez yeniden giriş yapar.
- The database manager is reached over HTTPS only, and opening a database asks for one click.
  Veritabanı yöneticisine yalnızca HTTPS ile ulaşılır; veritabanı açmak bir tıklama ister.
- Adding or removing a passkey and creating an API key ask for your password (and two-factor code).
  Passkey eklemek, silmek ve API anahtarı oluşturmak parolanızı (ve iki adımlı kodu) ister.
- An FTP password you choose must be at least 12 characters. One-click WordPress sign-in needs HTTPS.
  Kendi seçtiğiniz FTP parolası en az 12 karakter olmalı. Tek tıkla WordPress girişi HTTPS ister.
- The page cache is skipped for any request that carries a cookie, and site code can no longer open TCP ports of its own.
  Çerez taşıyan hiçbir istek sayfa önbelleğinden yanıtlanmaz; site kodu artık kendi TCP portunu açamaz.
- SSH keys and FTP accounts added before this version are not tied to the account that added them: check them by hand when you remove a user.
  Bu sürümden önce eklenen SSH anahtarları ve FTP hesapları ekleyen hesaba bağlı değildir: kullanıcı silerken elle kontrol edin.

## [1.4.14] - 2026-12-24

### Fixed · Düzeltilenler

- **Move a server, reading the old server**: the list of sites was read in one request with nothing on screen for up to six minutes. It now runs in its own unit and the page shows every step as it happens: connecting, the SSH key, signing in, each site read, each database found. A failure shows the whole log and the reason.
  **Sunucu taşı, eski sunucunun okunması**: site listesi tek bir istekte okunuyor ve altı dakikaya kadar ekranda hiçbir şey görünmüyordu. Artık kendi biriminde çalışıyor; sayfa her adımı anında gösteriyor: bağlanma, SSH anahtarı, oturum açma, okunan her site, bulunan her veritabanı. Hata olursa günlüğün tamamını ve nedenini gösteriyor.
- **Move a server, the log of the move** lists the fetched file and database sizes and which export command was used, and stays scrolled to its last line.
  **Sunucu taşı, taşıma günlüğü** alınan dosya ve veritabanı boyutlarını ve hangi dışa aktarma komutunun kullanıldığını gösteriyor; son satıra kayık kalıyor.
- **Move a server, error messages**: a CloudPanel site user, who cannot read CloudPanel's site list, is told to sign in as root or use the FTP move. Before, the message blamed the password. A refused password also mentions sshd's PermitRootLogin.
  **Sunucu taşı, hata iletileri**: CloudPanel'in site listesini okuyamayan site kullanıcısına root ile bağlanması ya da FTP taşımayı kullanması söyleniyor. Önceden ileti parolayı suçluyordu. Reddedilen parola için sshd'nin PermitRootLogin ayarı da anılıyor.

### Tested · Denenenler

- Moving from CloudPanel 2.5.4 on Ubuntu 24.04 as root: site list, PHP versions, WordPress, Laravel and static sites, every database CloudPanel records, the files and the database dumps. Not tried yet: the receiving side on a full ACpalius server, and the FTP move against a live server.
  CloudPanel 2.5.4 / Ubuntu 24.04'ten root ile taşıma: site listesi, PHP sürümleri, WordPress, Laravel ve statik siteler, CloudPanel'in kayıtlı tuttuğu her veritabanı, dosyalar ve veritabanı dökümleri. Henüz denenmedi: tam bir ACpalius sunucusunda alma tarafı ve canlı sunucuya karşı FTP taşıma.

## [1.4.13] - 2026-12-22

### Fixed · Düzeltilenler

- **Nightly malware scan**: the scan box no longer cuts off all network access, only what leaves this machine, so the scanner's own lookups no longer fail. A failed scan now writes an event, sends a notification (nightly scans) and shows a warning on Server health.
  **Gece kötü amaçlı yazılım taraması**: tarama kutusu artık tüm ağı değil yalnızca bu makineden çıkan trafiği kesiyor; tarayıcının kendi sorguları artık düşmüyor. Başarısız tarama olay yazıyor, bildirim gönderiyor (gece taramaları) ve Sunucu sağlığı'nda uyarı gösteriyor.
- **Visitor address behind Cloudflare**: the real visitor address is now read from Cloudflare traffic on every site, not only when "Accept only Cloudflare traffic" is on, so logs, IP rules and CrowdSec see the visitor.
  **Cloudflare arkasında ziyaretçi adresi**: gerçek ziyaretçi adresi artık yalnızca "Yalnızca Cloudflare trafiği" açıkken değil her sitede okunuyor; günlükler, IP kuralları ve CrowdSec ziyaretçiyi görüyor.
- **"Next run" of scheduled tasks** was always empty; it is now read in both formats systemd prints.
  **Zamanlanmış görevlerde "Sonraki çalışma"** hep boştu; systemd'in yazdığı iki biçim de okunuyor.
- **Scheduled task for a missing file**: saving a PHP task whose file is not in the project folder is refused with a clear message.
  **Olmayan dosya için görev**: dosyası proje klasöründe olmayan PHP görevi açık bir iletiyle reddediliyor.
- **HSTS**: turning it on also turns on the HTTPS redirect when the site has a certificate.
  **HSTS**: açıldığında, sitede sertifika varsa HTTPS yönlendirmesi de açılıyor.

### Added · Eklenenler

- **Server health** also checks a pending restart, PHP updates, other package updates and a failed nightly scan.
  **Sunucu sağlığı** bekleyen yeniden başlatmayı, PHP güncellemelerini, diğer paket güncellemelerini ve başarısız gece taramasını da denetliyor.
- **Real 404 for plain PHP sites**: a switch on the Vhost tab makes unknown addresses answer 404 instead of the home page. Off by default.
  **Düz PHP sitelerde gerçek 404**: Vhost sekmesindeki anahtar, olmayan adreslerin ana sayfa yerine 404 dönmesini sağlıyor. Varsayılan kapalı.

### Security · Güvenlik

- **Database manager over HTTPS**: when the panel has a name and certificate, the manager listens on loopback only and is served on port 8871 through the panel's HTTPS front, for signed-in administrators only. Without a panel name it keeps its own port as before.
  **Veritabanı yöneticisi HTTPS üzerinden**: panelin adı ve sertifikası varsa yönetici yalnızca loopback'te dinliyor ve 8871 portunda panelin HTTPS ön yüzünden, yalnızca oturum açmış yöneticilere sunuluyor. Panel adı yoksa eskisi gibi kendi portunda kalıyor.

## [1.4.12] - 2026-12-22

### Added · Eklenenler

- **Automatic backup for new sites**: the *New site* form has a box, ticked by default, that starts the site with a daily backup (last five, kept on this server).
  **Yeni siteler için otomatik yedek**: *Yeni site* formunda varsayılan işaretli bir kutu, siteyi günlük yedekle başlatır (son beş, bu sunucuda saklanır).
- **Isolation page**: "processor held back" now says in which period (the last day at most) and suggests a bigger profile when it happens often; a warning and a badge appear when disk limits are not enforced (no quota on the disk).
  **İzolasyon sayfası**: "işlemci kısıldı" artık hangi sürede olduğunu (en çok son bir gün) söylüyor, sık olursa daha büyük profil öneriyor; disk sınırları uygulanmıyorsa (diskte kota yok) uyarı ve rozet çıkıyor.
- **Events**: the same warning is one row with a count, and *Mark as solved* greys the earlier ones; a new occurrence shows as a new problem.
  **Olaylar**: aynı uyarı sayılı tek satırdır, *Çözüldü olarak işaretle* öncekileri soluklaştırır; yeniden olursa yeni sorun olarak görünür.
- **HSTS warning**: the site's Security tab warns when HSTS is on while the HTTPS redirect is off.
  **HSTS uyarısı**: sitenin Güvenlik sekmesi, HTTPS yönlendirmesi kapalıyken HSTS açıksa uyarır.
- **Installer**: `--public-ip A.B.C.D` sets the address by hand. The setup link now also stops working after one hour; `acpalius-cli setup-token` makes a new one.
  **Kurulum programı**: `--public-ip A.B.C.D` adresi elle verir. Kurulum bağlantısı artık bir saat sonra da geçersiz olur; `acpalius-cli setup-token` yenisini üretir.
- **The database manager switches itself off** after 30 minutes without a visit.
  **Veritabanı yöneticisi** 30 dakika ziyaret edilmezse kendiliğinden kapanır.
- **Updates**: the runbook says what the installer copies before it replaces anything and how to go back by hand.
  **Güncelleme**: runbook, kurulum programının bir şeyi değiştirmeden önce neyi kopyaladığını ve elle nasıl geri dönüleceğini anlatır.

### Fixed · Düzeltilenler

- **Usage bars were always empty**: the panel's security policy blocked the inline style that drew them. They are drawn again on every page (health, updates, transfer, memory, CPU, disk).
  **Kullanım çubukları hep boştu**: panelin güvenlik kuralı onları çizen satır içi stili engelliyordu. Artık her sayfada çiziliyor (sağlık, güncelleme, aktarım, bellek, işlemci, disk).
- **Settings → Check DNS** asks a public resolver and counts the server's public address as its own, so a name in `/etc/hosts` or a server behind NAT is no longer called "another server".
  **Ayarlar → DNS denetimi** genel bir çözümleyiciye sorar ve sunucunun genel adresini kendi adresi sayar; `/etc/hosts` içindeki ad ya da NAT arkasındaki sunucu artık "başka sunucu" sayılmaz.
- **Site list** shows WordPress, static and proxy sites with their own type, and the filter offers them.
  **Site listesi** WordPress, statik ve proxy siteleri kendi türüyle gösterir, süzgeç de onları sunar.
- Unknown addresses answer with a page and a link back; the notification bell is on every page for administrators; the new-site form checks the domain before sending; site tabs wrap and the file manager fits at 1400 px.
  Bilinmeyen adresler geri bağlantılı bir sayfa döner; bildirim zili yöneticiler için her sayfada; yeni site formu göndermeden önce alan adını denetler; site sekmeleri sarar, dosya yöneticisi 1400 px'te sığar.
- Server times such as `2026-12-21T11:22:19Z` show in the browser's time zone, like the charts; the firewall lists the FTP passive ports as one row; the process list no longer offers to end sshd, systemd, databases and OpenResty.
  `2026-12-21T11:22:19Z` gibi sunucu saatleri grafikler gibi tarayıcının saat diliminde görünür; güvenlik duvarı FTP pasif portlarını tek satırda gösterir; süreç listesi artık sshd, systemd, veritabanları ve OpenResty için sonlandırma sunmaz.
- Release notes no longer show `*Vhost*` asterisks; CrowdSec times lose their fractions; GB is used everywhere; "Time" in chart legends is translated; the WordPress card and the database manager card say the right thing; search opens the first result on Enter and puts exact page names first; the Admin pages have their own tab titles.
  Sürüm notlarında artık `*Vhost*` yıldızları yok; CrowdSec süreleri kesirsiz; her yerde GB; grafik açıklamasındaki "Time" çevrildi; WordPress ve veritabanı yöneticisi kartları doğru metni söyler; aramada Enter ilk sonucu açar, tam sayfa adları başa gelir; Yönetim sayfalarının kendi sekme başlıkları var.
- The nightly malware scan now writes the real reason to the Events page when the signature update fails.
  Gece kötü amaçlı yazılım taraması, imza güncellemesi başarısız olursa gerçek nedeni Olaylar sayfasına yazar.

## [1.4.11] - 2026-12-22

### Fixed · Düzeltilenler

- **Public IPv4 detection behind NAT**: the installer now splits addresses on a literal dot, so a public address such as `203.0.113.7` is accepted instead of being mistaken for an unreachable private address.
  **NAT arkasındaki genel IPv4 algılama**: kurulum programı adresleri artık gerçek nokta karakterinden böler; böylece `203.0.113.7` gibi genel adres yanlışlıkla erişilemez özel adres sayılmaz.

## [1.4.10] - 2026-12-22

### Fixed · Düzeltilenler

- **The installer now prints the public panel address behind NAT**: when the server's route address is private, it detects the public IPv4 address and uses it in the first-run setup URL. If detection fails, the address is marked as unverified instead of silently printing an unreachable private address.
  **Kurulum programı NAT arkasındaki panelin genel adresini artık yazıyor**: sunucunun çıkış adresi özel ağ adresiyse genel IPv4 adresini algılar ve ilk kurulum adresinde kullanır. Algılama başarısız olursa erişilemeyen özel adresi sessizce yazmak yerine adres doğrulanmamış olarak işaretlenir.

## [1.4.9] - 2026-12-21

### Added · Eklenenler

- **Ready-made vhost settings** (site *Vhost* tab), each with an info box: security headers, HSTS, refuse unusual request methods, refuse traffic-only crawlers, no hotlinking of your images, no camera/microphone/location, compress text, let browsers keep images and styles for a month. The panel writes the lines in the right place and checks them before they go live.
  **Hazır vhost ayarları** (site *Vhost* sekmesi), her biri bilgi kutusuyla: güvenlik başlıkları, HSTS, olağan dışı istek yöntemlerini reddet, yalnızca trafik tüketen botları engelle, resimlerin başka sitelerce gösterilmesini engelle, kamera/mikrofon/konumu kapat, metni sıkıştır, tarayıcı resim ve stilleri bir ay saklasın. Panel satırları doğru yere yazar ve yayına girmeden önce denetler.
- **Folder and file rules** without touching the vhost file: hide a folder, block a file, put a password on a folder (PHP in it is covered too), open a folder to one address only, redirect a page.
  **Klasör ve dosya kuralları**, vhost dosyasına dokunmadan: klasörü gizle, dosyaya erişimi kapat, klasöre parola koy (içindeki PHP de kapsanır), klasörü yalnızca tek adrese aç, sayfayı yönlendir.
- **A progress bar for Let's Encrypt**: percent and the step it is on (account, order, proof, signing, install). The order runs in the background and the page follows it.
  **Let's Encrypt için ilerleme çubuğu**: yüzde ve hangi adımda olduğu (hesap, sipariş, doğrulama, imzalama, kurulum). Sipariş arka planda çalışır, sayfa onu izler.
- **Command line**: `users list`, `users delete`, `sites list`, `sites delete`, `sites lets-encrypt`, `sites install-certificate`. All commands, and where each CloudPanel `clpctl` command went, are in `docs/CLI.md`.
  **Komut satırı**: `users list`, `users delete`, `sites list`, `sites delete`, `sites lets-encrypt`, `sites install-certificate`. Tüm komutlar ve her CloudPanel `clpctl` komutunun karşılığı `docs/CLI.tr.md` içinde.

### Fixed · Düzeltilenler

- **Let's Encrypt behind Cloudflare's proxy**: with a Cloudflare account connected, a proxied domain is now proven with a DNS record instead of a file, which the proxy used to get in the way of. Without an account, the error says what to do.
  **Cloudflare proxy'si arkasında Let's Encrypt**: Cloudflare hesabı bağlıysa proxy'li alan adı artık dosya yerine DNS kaydıyla doğrulanır; proxy bu dosyaya engel olabiliyordu. Hesap yoksa hata ne yapılacağını söyler.
- **"Redirect HTTP to HTTPS" could not be saved**: the checkbox saved itself with a script the panel's security rules block, and its Save button was hidden. It has a real Save button now. The same fault is gone from the delete buttons of SSL, scheduled tasks and DNS.
  **"HTTP'yi HTTPS'e yönlendir" kaydedilemiyordu**: kutu kendini panelin güvenlik kurallarının engellediği bir betikle kaydediyordu ve Kaydet düğmesi gizliydi. Artık gerçek bir Kaydet düğmesi var. Aynı hata SSL, zamanlanmış görevler ve DNS'in silme düğmelerinden de kaldırıldı.
- **Which certificate visitors see**: the Cloudflare tab now explains that, with the orange cloud on, visitors get Cloudflare's own certificate (from Let's Encrypt or Google), and the Origin certificate is only used between Cloudflare and the server.
  **Ziyaretçiler hangi sertifikayı görür**: Cloudflare sekmesi artık turuncu bulut açıkken ziyaretçilere Cloudflare'ın kendi sertifikasının (Let's Encrypt veya Google'dan) sunulduğunu, Origin sertifikasının yalnızca Cloudflare ile sunucu arasında kullanıldığını açıklar.

### Removed · Kaldırılanlar

- The "This can take a minute." note next to the Let's Encrypt button.
  Let's Encrypt düğmesinin yanındaki "Bu bir dakika sürebilir." notu.

## [1.4.8] - 2026-12-21

### Added · Eklenenler

- **Daily update check**: once a day the server looks for news in the panel, PHP, OpenResty, Pure-FTPd, CrowdSec and the other packages, and rings the notification bell when the list changes. Nothing is installed unless you ask.
  **Günlük güncelleme denetimi**: sunucu günde bir kez panelde, PHP'de, OpenResty'de, Pure-FTPd'de, CrowdSec'te ve diğer paketlerde yenilik arar; liste değişince bildirim zilini çalar. İstemedikçe hiçbir şey kurulmaz.
- **Restart server** (top right of *Instance*): a graceful restart, or a hard reset that does not stop the services first.
  **Sunucuyu yeniden başlat** (*Instance* sayfasının sağ üstü): düzgün yeniden başlatma veya servisleri durdurmadan sert sıfırlama.
- **Release notes** page (*Updates → Release notes*) shows what each version brought, in your language.
  **Sürüm notları** sayfası (*Güncelleme → Sürüm notları*) her sürümün neler getirdiğini kendi dilinizde gösterir.

### Changed · Değişenler

- **The Updates page** is redesigned: the panel on top with its version and status, then one table of components with their state, the new versions and a button each.
  **Güncelleme sayfası** yeniden tasarlandı: üstte panel (sürüm ve durum), altında bileşenlerin durumunu, yeni sürümlerini ve birer düğmesini gösteren tek tablo.
- **The watchdog now watches CrowdSec and Pure-FTPd** (while FTP is on) and restarts them when they fall, like the other services; it tells you if they stay down.
  **Watchdog artık CrowdSec ve Pure-FTPd'yi de izler** (FTP açıkken); düşerlerse diğer servisler gibi yeniden başlatır, ayakta kalmazlarsa haber verir.

### Fixed · Düzeltilenler

- **Pure-FTPd did not start** (`Invalid configuration file /etc/pure-ftpd/conf/Umask: "022:022" not two octal numbers`): the file now holds `022 022`, which Debian's wrapper reads. Turn FTP off and on once, or restart it from Services.
  **Pure-FTPd başlamıyordu** (`Umask: "022:022" not two octal numbers`): dosya artık Debian sarmalayıcısının okuduğu `022 022` değerini taşır. FTP'yi bir kez kapatıp açın veya Servisler'den yeniden başlatın.

## [1.4.7] - 2026-12-21

### Added · Eklenenler

- **Events page in tabs**: system events, the audit log and background jobs are tabs of one page; click a line to see all of it below: when, who, how it ended and why. A failed unit now carries the last lines of its journal, and a failed FTP restore says what the server said.
  **Sekmeli Olaylar sayfası**: sistem olayları, denetim kaydı ve arka plan işleri tek sayfada sekmeler; bir satıra tıklayınca altında tamamı görünür: ne zaman, kim, nasıl bitti ve neden. Başarısız bir birim artık günlüğünün son satırlarını taşır; başarısız FTP yeniden başlatması sunucunun ne dediğini yazar.
- **FTP in Service Settings**: the FTP server, TLS and connection limits are set there too.
  **Servis ayarlarında FTP**: FTP sunucusu, TLS ve bağlantı sınırları artık burada da ayarlanır.
- **Moving a server over FTP/FTPS**: the files of one site can be fetched with FTP login details. The database is not moved, and the page says so. SSH moves also work with a CloudPanel site user. `sshpass` and `lftp` are installed when missing.
  **FTP/FTPS ile sunucu taşıma**: tek bir sitenin dosyaları FTP bilgileriyle alınabilir. Veritabanı taşınmaz ve sayfa bunu söyler. SSH taşıma CloudPanel site kullanıcısıyla da çalışır. `sshpass` ve `lftp` eksikse kurulur.

### Fixed · Düzeltilenler

- Starting Pure-FTPd from Services while FTP is off left a failed unit; it now asks for FTP to be turned on first, and writes its settings before every start.
  FTP kapalıyken Servisler'den Pure-FTPd başlatmak hatalı birim bırakıyordu; artık önce FTP'nin açılmasını ister ve her başlatmadan önce ayarlarını yazar.
- The SSH key lookup of a server move now says why it got no answer.
  Sunucu taşımada SSH anahtarı sorgusu yanıt alamazsa nedenini söyler.

## [1.4.6] - 2026-12-20

### Added · Eklenenler

- **CrowdSec on and off** (*Security → CrowdSec*): a button turns CrowdSec (and its firewall bouncer, if there is one) on or off, now and at boot. It could only be started before.
  **CrowdSec aç/kapat** (*Güvenlik → CrowdSec*): bir düğme CrowdSec'i (varsa güvenlik duvarı bouncer'ıyla birlikte) hem şimdi hem açılışta açar veya kapatır. Önceden yalnızca açılabiliyordu.
- **Search an address in the bans**: type an IP address or network and see whether it is banned (a ban of a whole range is found by one of its addresses), lift the ban from the result, and add the address to the whitelist so it is never banned.
  **Yasaklarda adres arama**: bir IP adresi veya ağ yazın, yasaklı olup olmadığını görün (tüm bir aralığın yasağı, içindeki bir adresle de bulunur), sonuçtan yasağı kaldırın ve bir daha yasaklanmaması için adresi beyaz listeye ekleyin.
- **Pure-FTPd in Services**: the FTP server is listed with the other services and can be started, stopped and restarted there. *Settings → FTP* now also sets the most connections at once, per address, and how long an idle connection stays.
  **Servisler'de Pure-FTPd**: FTP sunucusu diğer servislerle birlikte listelenir; buradan başlatılır, durdurulur, yeniden başlatılır. *Ayarlar → FTP* artık aynı anda en çok bağlantıyı, adres başına bağlantıyı ve boştaki bağlantının ne kadar kalacağını da ayarlar.
- **Moving a server without root**: sign in as a site's own user (for example a CloudPanel site user) to move the sites in that user's home folder. The database is dumped with the login found in the site's `wp-config.php` or `.env`.
  **Root olmadan sunucu taşıma**: bir sitenin kendi kullanıcısıyla (örneğin CloudPanel site kullanıcısı) bağlanıp o kullanıcının ev klasöründeki siteleri taşıyın. Veritabanı, sitenin `wp-config.php` veya `.env` dosyasındaki girişle alınır.

### Changed · Değişenler

- **Malware scan time** is chosen from a list of hours, and the server's own clock is shown beside it.
  **Zararlı yazılım taraması saati** bir saat listesinden seçilir ve yanında sunucunun kendi saati gösterilir.
- **Moving a server names the problem**: instead of one general message, the page says what failed: wrong user or password, nothing listening on the port, no answer in time, a name that does not resolve, a changed server key, a closed connection, a missing `sshpass`, a refused database login.
  **Sunucu taşıma sorunu adıyla söyler**: tek bir genel mesaj yerine neyin başarısız olduğunu yazar: yanlış kullanıcı veya parola, portta dinleyen yok, zamanında yanıt yok, çözülmeyen ad, değişmiş sunucu anahtarı, kapanan bağlantı, eksik `sshpass`, reddedilen veritabanı girişi.

## [1.4.5] - 2026-12-18

### Fixed · Düzeltilenler

- **Turn on disk quotas** (*Server health*) now finishes the job on servers whose kernel lacks the quota file format (`Quota format not supported in kernel`, common on virtual servers): it loads `quota_v2`, installs `linux-modules-extra` for the running kernel when needed, keeps the module loaded after restarts, and can be pressed again after an earlier attempt stopped half way. The refusal messages say what is wrong (the disk is not in `/etc/fstab`, or something already exists) instead of one text for all.
  **Disk kotalarını aç** (*Sunucu sağlığı*) artık çekirdeğinde kota dosya biçimi bulunmayan sunucularda (`Quota format not supported in kernel`, sanal sunucularda yaygın) işi sonuna kadar götürür: `quota_v2` modülünü yükler, gerekirse çalışan çekirdek için `linux-modules-extra` kurar, modülü yeniden başlatmalarda yüklü tutar ve önceki deneme yarıda kalmışsa tekrar basılabilir. Reddedilme mesajları artık tek bir metin yerine neyin yanlış olduğunu söyler (disk `/etc/fstab` içinde yok ya da zaten var).
- A disk mounted with `usrquota` while the kernel had the quotas switched off made applying a site fail; it is now treated like having no quotas (the disk limit is not enforced) until they are switched on.
  Disk `usrquota` ile bağlanmış ama çekirdekte kotalar kapalıyken bir sitenin uygulanması hata veriyordu; artık kotalar açılana kadar kota yokmuş gibi (disk sınırı uygulanmaz) ele alınır.

## [1.4.4] - 2026-12-18

### Added · Eklenenler

- **Isolation** (*Tools → Isolation*): one place for what every site may take from the server, built on profiles like a hosting plan. A profile is a named set of limits; Starter, Standard, Business and Performance come with the panel. A site follows a profile, or has limits of its own. Changing a profile can update the sites that follow it at the same time, or leave them as they are and mark them "behind". Each account has a default profile for its new sites and a budget (memory and disk) that all its sites together may not exceed; a site manager cannot choose a bigger profile than the one given.
  **İzolasyon** (*Araçlar → İzolasyon*): her sitenin sunucudan ne kadar alabileceği tek yerde, hosting paketleri gibi profillerle yönetilir. Profil, adı olan bir sınır takımıdır; Starter, Standard, Business ve Performance panelle birlikte gelir. Bir site profili izler veya kendi sınırlarına sahip olur. Profil değişince, onu izleyen siteler aynı anda güncellenebilir ya da olduğu gibi bırakılıp "geride" diye işaretlenir. Her hesabın yeni siteleri için varsayılan profili ve tüm sitelerinin toplamda aşamayacağı bir bütçesi (bellek ve disk) vardır; site yöneticisi kendisine verilenden büyük profil seçemez.
- **New limits per site**: processes (TasksMax), disk share and disk read/write speed, number of files (inodes), PHP workers, and for databases the connections and the queries an hour of the site's database users. Every site also gets a slice of its own, so memory, processor, processes and disk speed are limited for everything the site runs together (PHP, scheduled tasks and what they start), not one service at a time.
  **Siteye yeni sınırlar**: süreç sayısı (TasksMax), disk payı ve disk okuma/yazma hızı, dosya sayısı (inode), PHP işçileri; veritabanları için sitenin veritabanı kullanıcılarının bağlantı sayısı ve saatlik sorgu sayısı. Her siteye ayrıca kendi dilimi (slice) verilir; böylece bellek, işlemci, süreç ve disk hızı, sitenin çalıştırdığı her şey için (PHP, zamanlanmış görevler ve başlattıkları) birlikte sınırlanır, tek tek servis için değil.
- **What each site runs into**: on the Isolation page every site shows how close it is to its memory and process limits, and how often the kernel stopped it at a ceiling, killed a process for memory, or held back its processor.
  **Siteler neye çarpıyor**: İzolasyon sayfasında her site bellek ve süreç sınırlarına ne kadar yaklaştığını, çekirdeğin onu kaç kez bir sınırda durdurduğunu, bellek yüzünden süreç kapattığını veya işlemcisini kıstığını gösterir.
- **Fixes on the health list**: "no swap" and "disk limits are not enforced" now have a button each. One creates a swap file of 1 to 8 GB (never more than half of the free disk) and keeps it in `/etc/fstab`; the other installs the quota tools, adds `usrquota` to the disk of the sites in `/etc/fstab` and remounts it, putting everything back if a step fails.
  **Sağlık listesinde düzeltmeler**: "takas alanı yok" ve "disk sınırları uygulanmıyor" uyarılarının artık birer düğmesi var. Biri 1–8 GB'lık bir takas dosyası oluşturur (boş diskin yarısından fazlasını asla kullanmaz) ve `/etc/fstab`'ta tutar; diğeri kota araçlarını kurar, sitelerin diskine `/etc/fstab`'ta `usrquota` ekler ve diski yeniden bağlar; bir adım başarısız olursa her şeyi geri alır.
- **Real attack tests in CI**: a new job installs the files of a site on a real systemd, starts php-fpm under them and attacks from inside PHP (other sites' files, the panel's secrets, the sandbox, fork bombs, processor and memory hogs), and checks the numbers the kernel reports against the panel's own reader.
  **CI'da gerçek saldırı testleri**: yeni bir iş, bir sitenin dosyalarını gerçek bir systemd üzerine kurar, php-fpm'i bunların altında çalıştırır ve PHP'nin içinden saldırır (başka sitelerin dosyaları, panelin sırları, kum havuzu, fork bombası, işlemci ve bellek canavarları); çekirdeğin bildirdiği sayıları panelin kendi okuyucusuyla karşılaştırır.

### Changed · Değişenler

- The limits of a site are set in Isolation; the resource card of a site's settings shows them and links there. New sites in *Add site* take a profile instead of four numbers, and a site manager's new sites always take their account's profile.
  Sitenin sınırları İzolasyon'dan ayarlanır; site ayarlarındaki kaynak kartı onları gösterir ve oraya bağlanır. *Site ekle*'de yeni siteler dört sayı yerine bir profil alır; site yöneticisinin yeni siteleri her zaman hesabının profilini alır.
- PHP and scheduled-task services are confined further: other users' processes are invisible, the kernel's settings, logs, clock and host name are closed, no namespaces, no capabilities at all, and the panel's keys and the copies of other sites are out of sight even if a file mode were wrong.
  PHP ve zamanlanmış görev servisleri daha sıkı kısıtlanır: başka kullanıcıların süreçleri görünmez, çekirdeğin ayarları, günlükleri, saati ve sunucu adı kapalıdır; ad alanı ve hiçbir yetki yoktur; panelin anahtarları ve diğer sitelerin kopyaları dosya izni yanlış olsa bile görünmez.
- After the upgrade every site is applied once, so its PHP service restarts once.
  Yükseltmeden sonra her site bir kez yeniden uygulanır; PHP servisi bir kez yeniden başlar.

## [1.4.3] - 2026-12-18

### Added · Eklenenler

- **Server health** (*Tools → Server health*): the server is scanned for settings that are wrong or missing (two-factor login of every administrator, panel domain, firewall, malware scan, database manager, root sign-in, plain FTP, Let's Encrypt test mode, notification channel, panel updates, backups and an off-site copy, HTTPS and PHP versions of the sites, disk limits, hostname, full disk, swap), each with a link to where it is fixed. The score shows on the dashboard and reads 100% when everything is done.
  **Sunucu sağlığı** (*Araçlar → Sunucu sağlığı*): sunucu hatalı veya eksik ayarlar için taranır (her yöneticinin iki adımlı girişi, panel alan adı, güvenlik duvarı, zararlı yazılım taraması, veritabanı yöneticisi, root girişi, şifresiz FTP, Let's Encrypt test modu, bildirim kanalı, panel güncellemesi, yedekler ve sunucu dışı kopya, sitelerin HTTPS ve PHP sürümleri, disk sınırları, sunucu adı, dolu disk, swap); her biri düzeltileceği sayfaya bağlanır. Skor dashboard'da görünür, her şey tamamlanınca %100 olur.
- **First-run dialog**: the dashboard opens a window with the server health and the recommended settings. "Do not show again" closes it for good.
  **İlk kurulum penceresi**: dashboard, sunucu sağlığını ve önerilen ayarları gösteren bir pencere açar. "Bir daha gösterme" kalıcı olarak kapatır.

### Changed · Değişenler

- The "Do these next" card of the dashboard is replaced by the health score and the dialog.
  Dashboard'daki "Sırada bunlar var" kartı yerini sağlık skoruna ve pencereye bıraktı.
- Explanations no longer fill the pages: a "?" beside a setting opens them in a window. Forms keep their buttons on the same row as the fields, and the checkboxes keep their "?" next to them.
  Açıklamalar artık sayfaları doldurmaz: ayarın yanındaki "?" onları bir pencerede açar. Formlarda düğmeler alanlarla aynı satırda durur, onay kutularının "?" simgesi yanlarında yer alır.

## [1.4.2] - 2026-12-18

### Added · Eklenenler

- **Clean up** (*Tools → Clean up*): shows what can be freed and removes what you tick: old journal entries, apt downloads, rotated logs older than 30 days, files left in `/tmp` for days, crash reports and unfetched backup downloads. Sites, databases, backups, the panel's data and the system itself are never touched; links are never followed.
  **Temizlik** (*Araçlar → Temizlik*): açılabilecek yeri gösterir ve işaretlediklerinizi siler: eski günlük kayıtları, apt indirmeleri, 30 günden eski döndürülmüş günlükler, günlerdir `/tmp` içinde duran dosyalar, çökme raporları ve alınmamış yedek indirmeleri. Siteler, veritabanları, yedekler, panelin verisi ve sistemin kendisi asla etkilenmez; bağlantılar izlenmez.
- **DNS servers** (*Settings*): Cloudflare, Google, Quad9 or your own addresses. The change is tried first and undone when nothing answers.
  **DNS sunucuları** (*Ayarlar*): Cloudflare, Google, Quad9 veya kendi adresleriniz. Değişiklik önce denenir, yanıt gelmezse geri alınır.

### Changed · Değişenler

- The Tools page shows an icon, a title and what each tool is for.
  Araçlar sayfasında her aracın simgesi, adı ve ne işe yaradığı görünür.
- Documentation and forum links point to a.cpalius.com.
  Dokümantasyon ve forum bağlantıları a.cpalius.com adresine gider.

## [1.4.1] - 2026-12-18

From here on, releases are 1.4.x (up to 1.4.100). · Bundan sonraki sürümler 1.4.x olarak çıkar (1.4.100'e kadar).

### Changed · Değişenler

- **Applications are chosen while a site is added**: WordPress, Joomla, Drupal, Laravel or Symfony in the *Add site* window. The dashboard no longer has installation cards.
  **Uygulama, site eklenirken seçilir**: *Site ekle* penceresinde WordPress, Joomla, Drupal, Laravel veya Symfony. Gösterge panelinde kurulum kartları yok.
- The domain and certificate state is part of the site overview, with a shield when the certificate is valid.
  Alan adı ve sertifika durumu site özetinde; sertifika geçerliyse kalkan simgesi görünür.
- **Menu**: a *Tools* page holds moving a server, updates and backups; roles are under *Users*, which also has an edit button on your own line. The sidebar shows the version and marks a waiting update.
  **Menü**: *Araçlar* sayfasında taşıma, güncelleme ve yedekleme var; roller *Kullanıcılar* altında, kendi satırınızda da düzenle düğmesi var. Kenar çubuğu sürümü ve bekleyen güncellemeyi gösterir.
- **Updates** is one page with the panel, the services and the operating system, each with its own check and update button.
  **Güncelleme** tek sayfada: panel, servisler ve işletim sistemi; her birinde ayrı denetle ve güncelle düğmesi.

### Fixed · Düzeltilenler

- Starting a panel update no longer shows an error; the panel notifies you when it is done or fails.
  Panel güncellemesi başlatınca artık hata görünmüyor; bitince veya başarısız olunca bildirim gelir.
- Static and proxy sites were reported as rebuilt at every start of the daemon.
  Statik ve proxy siteleri daemon her açıldığında yeniden kuruldu diye bildiriliyordu.
- Pure-FTPd left as a failed unit while FTP is off is now stopped and disabled.
  FTP kapalıyken hatalı birim olarak kalan Pure-FTPd artık durdurulup devre dışı bırakılıyor.
- The disk quota warning is given once, with what to do.
  Disk kotası uyarısı bir kez verilir ve ne yapılacağını söyler.

### Security · Güvenlik

- Prebuilt releases are signed; the installer checks the signature.
  Hazır sürümler imzalıdır; kurulum betiği imzayı doğrular.

## [1.4.0] - 2026-12-18

### Added · Eklenenler

- **System updates** (*Admin Area → System updates*): see what is new for PHP, OpenResty, MariaDB, PostgreSQL, Redis, Varnish, CrowdSec, Pure-FTPd, OpenSSH and OpenSSL and update each one on its own. Changed settings are kept, nothing is removed. A patch can be installed only after its repository has published it.
  **Güncelleme sistemi** (*Yönetim → Güncelleme sistemi*): PHP, OpenResty, MariaDB, PostgreSQL, Redis, Varnish, CrowdSec, Pure-FTPd, OpenSSH ve OpenSSL için yenilikleri görün ve her birini ayrı güncelleyin. Değiştirilmiş ayarlar korunur, paket kaldırılmaz. Yama ancak deposu yayınladıktan sonra kurulabilir.

### Security · Güvenlik

- **PHP security updates now install on their own** where automatic updates are on: the sites' PHP repository was not covered before. A replaced PHP is restarted.
  **PHP güvenlik güncellemeleri artık kendiliğinden kuruluyor** (otomatik güncelleme açıksa): sitelerin PHP deposu önceden kapsam dışıydı. Değişen PHP yeniden başlatılıyor.
- PHP files uploaded to `images/` or `sites/*/files/` are not run.
  `images/` ya da `sites/*/files/` klasörlerine yüklenen PHP dosyaları çalıştırılmıyor.
- The documentation no longer says releases are signed: the signing key is not set up yet.
  Belgeler artık yayınların imzalı olduğunu söylemiyor: imza anahtarı henüz tanımlı değil.

## [1.3.0] - 2026-12-18

### Added · Eklenenler

- **Applications**: put Joomla, Drupal, Laravel or Symfony on an empty PHP 8.3+ site, ready to use and with no setup wizard left open. **Not yet tried on a real server.**
  **Uygulamalar**: boş bir PHP 8.3+ sitesine Joomla, Drupal, Laravel veya Symfony; kullanıma hazır, açık kurulum sihirbazı yok. **Gerçek sunucuda henüz denenmedi.**
- The update page shows a progress bar, the stage and the live log.
  Güncelleme sayfası ilerleme çubuğu, aşama ve canlı günlük gösteriyor.
- The panel's address is checked against DNS and gets its certificate in one step; a site's page shows its domain, DNS and certificate.
  Panel adresi DNS'e göre denetleniyor ve sertifikası tek adımda alınıyor; site sayfası alan adı, DNS ve sertifika durumunu gösteriyor.

### Changed · Değişenler

- **Until the panel has a domain it serves HTTPS** with its own certificate on port 8870; plain HTTP is redirected.
  **Panele alan adı verilene kadar HTTPS sunuyor** (8870, kendi sertifikasıyla); düz HTTP yönlendiriliyor.
- The malware scan runs in a sandbox, FTP with required TLS also encrypts data, and end-of-life PHP versions carry a warning.
  Zararlı yazılım taraması kum havuzunda; TLS zorunlu FTP veriyi de şifreliyor; destek süresi dolmuş PHP sürümleri uyarı taşıyor.
- Read-only roles no longer see buttons that would be refused.
  Salt okunur roller reddedilecek düğmeleri artık görmüyor.

## [1.2.1] - 2026-12-17

### Added · Eklenenler

- **Move a server** shows a progress bar, the step each site is at and the live log, and you can skip a site, cancel the whole move or retry a site that was not moved.
  **Sunucu taşı** ilerleme çubuğunu, her sitenin bulunduğu adımı ve canlı günlüğü gösteriyor; bir siteyi atlayabilir, taşımayı tümden iptal edebilir ya da taşınamayan siteyi yeniden deneyebilirsiniz.

### Fixed · Düzeltilenler

- Every database CloudPanel records for a site is moved, not only the one `wp-config.php` or `.env` names. A missing one can be typed in the site list.
  CloudPanel'in bir site için kayıtlı tuttuğu tüm veritabanları taşınıyor; yalnızca `wp-config.php` ya da `.env` içinde adı geçen değil. Eksik olanı site listesinde yazabilirsiniz.
- A moved project's `.env` is pointed at its new database.
  Taşınan projenin `.env` dosyası yeni veritabanına yönlendiriliyor.
- A PHP version that is not installed is reported before anything is made, and a retry fills the half-made site instead of leaving it empty.
  Kurulu olmayan PHP sürümü hiçbir şey oluşturulmadan bildiriliyor; yeniden deneme yarım kalan siteyi boş bırakmak yerine dolduruyor.

## [1.2.0] - 2026-12-17

### Added · Eklenenler

- **Move a server** (*Admin Area → Move a server*): sign in to an old CloudPanel server over SSH, confirm its key, pick the sites and move them with their files and databases. The password is not stored. **Not yet tried against a real CloudPanel**: check the moved sites before pointing DNS at the new server. A database that no `wp-config.php` or `.env` names is not found.
  **Sunucu taşı** (*Yönetim → Sunucu taşı*): eski CloudPanel sunucusuna SSH ile bağlanın, anahtarını onaylayın, siteleri seçip dosya ve veritabanlarıyla taşıyın. Parola saklanmaz. **Gerçek bir CloudPanel'de henüz denenmedi**: DNS'i yeni sunucuya çevirmeden taşınan siteleri kontrol edin. Hiçbir `wp-config.php` ya da `.env` içinde adı geçmeyen veritabanı bulunmaz.

### Fixed · Düzeltilenler

- An update ran the old installer to the end, so steps a new release added (restic for backups) were skipped. The installer now starts again as the new one. **If backups fail on an updated server, run `acpalius-cli update --force` once.**
  Güncelleme eski kurulum betiğini sonuna kadar çalıştırıyor, yeni sürümün eklediği adımlar (yedek için restic) atlanıyordu. Betik artık yenisi olarak yeniden başlıyor. **Güncellenmiş sunucuda yedek alınamıyorsa bir kez `acpalius-cli update --force` çalıştırın.**
- WordPress one-click sign-in could not write its sign-in file.
  WordPress tek tıkla giriş, giriş dosyasını yazamıyordu.
- A refused change now says why on the Events page.
  Reddedilen işlemin nedeni artık Olaylar sayfasında yazıyor.
- A CrowdSec collection that fails to install is tried again after refreshing the hub index.
  Kurulamayan CrowdSec koleksiyonu, hub dizini yenilenip tekrar deneniyor.
- The site page showed the same summary twice.
  Site sayfası aynı özeti iki kez gösteriyordu.
- The operating system's own boot services no longer raise a warning.
  İşletim sisteminin açılış servisleri artık uyarı üretmiyor.

## [1.1.0] - 2026-12-17

### Added · Eklenenler

- **New panel design**: one white side menu, a server summary at the top of the dashboard, calmer cards and tables, a new sign-in page, and a light blue palette with yellow main buttons and the red of the logo.
  **Yeni panel tasarımı**: tek beyaz yan menü, gösterge panelinin başında sunucu özeti, daha sade kart ve tablolar, yeni giriş sayfası; açık mavi palet, sarı ana düğmeler ve logonun kırmızısı.
- **Back up and update WordPress** in one button: the database is exported first, then core, plugins and themes are updated.
  **WordPress'i yedekleyip güncelleme** tek düğmeyle: önce veritabanı dışa aktarılır, sonra çekirdek, eklentiler ve temalar güncellenir.
- **Move a site in from another server**: `acpalius-cli import <domain> --files DIR --sql FILE` makes the site, copies the files as the site's own user and loads the database with that database's user only.
  **Başka sunucudan site taşıma**: `acpalius-cli import <alan-adı> --files KLASÖR --sql DOSYA` siteyi açar, dosyaları sitenin kendi kullanıcısıyla kopyalar, veritabanını yalnızca o veritabanının kullanıcısıyla yükler.
- **Signed releases, ready to switch on**: once a signing key is set up (`scripts/release-key.sh`), the installer downloads programs for amd64 and arm64 and checks their ed25519 signature; until then every server builds from source.
  **İmzalı sürümler hazır**: imza anahtarı tanımlanınca (`scripts/release-key.sh`) kurulum amd64 ve arm64 hazır programlarını indirip ed25519 imzasını doğrular; o zamana kadar her sunucu kaynaktan derler.
- **Update from the panel** (*Instance → Update*): check for a new release, install it, read the log.
  **Panelden güncelleme** (*Instance → Güncelleme*): yeni sürümü denetleyin, kurun, günlüğünü okuyun.
- **Hardening per site** (*Security* tab): security headers, HSTS, and on WordPress `xmlrpc.php` blocked and sign-in attempts slowed. Backup, dump and key files are never served.
  **Site başına sıkılaştırma** (*Güvenlik* sekmesi): güvenlik başlıkları, HSTS; WordPress'te `xmlrpc.php` engeli ve yavaşlatılan giriş denemeleri. Yedek, döküm ve anahtar dosyaları hiçbir zaman sunulmaz.
- **`doctor` names generated files that were changed by hand.**
  **`doctor` elle değiştirilmiş üretilen dosyaları gösterir.**
- **Suspend and resume a site** (administrator only): it answers 503 and its scheduled tasks stop.
  Siteyi **askıya alma ve yeniden açma** (yalnızca yönetici): 503 döner, zamanlanmış görevleri durur.
- **API for billing systems**: suspend, resume and limits; Prometheus metrics at `/api/v1/metrics`; the description at `/api/v1/openapi.json`.
  Faturalama için **API**: askıya alma, açma ve limitler; `/api/v1/metrics` altında Prometheus ölçümleri; `/api/v1/openapi.json` altında API tanımı.
- **Saving an edited vhost asks for your password again.**
  **Elle düzenlenen vhost kaydedilirken parolanız yeniden sorulur.**
- **An administrator cannot lock themselves out**: the address they signed in from is not banned for seven days.
  **Yönetici kendini kilitleyemez**: giriş yaptığı adres yedi gün boyunca engellenmez.
- **See what a scheduled task printed** (*Cron* tab); only lines written by the site's own account.
  Zamanlanmış görevin **çıktısını görme** (*Cron* sekmesi); yalnızca sitenin kendi hesabının yazdığı satırlar.
- **Keep a copy of the server's secret key**: `acpalius-cli secret-key export` and `import`, so a rebuilt server can open its backups.
  Sunucunun **gizli anahtarının kopyası**: `acpalius-cli secret-key export` ve `import`; yeniden kurulan sunucu yedeklerini açabilir.
- **Two-factor recovery codes**: ten one-use codes, shown once, for a lost phone.
  İki adımlı doğrulama için **kurtarma kodları**: telefon kaybına karşı, bir kez gösterilen on tek kullanımlık kod.
- **Passkeys**: sign in with a fingerprint, face or PIN, without a password (panel on its own domain).
  **Passkey**: parmak izi, yüz ya da PIN ile parolasız giriş (panel kendi alan adındayken).
- **Sign in as a site manager** (60 minutes) and **one-time support links**; what is done there is logged under who did it.
  **Yöneticinin kullanıcı hesabına girmesi** (60 dakika) ve **tek kullanımlık destek bağlantısı**; yapılanlar yapanın adıyla kaydedilir.
- The panel can be **added to a phone's home screen**; **Ctrl+K** goes to the search.
  Panel **telefonun ana ekranına eklenebilir**; **Ctrl+K** aramaya götürür.
- **File integrity watch**: a critical alert when the panel's programs, sshd, sudoers, cron or root's keys change (`acpalius-cli integrity check|accept`).
  **Dosya bütünlüğü izleme**: panel programları, sshd, sudoers, cron ya da root anahtarları değişince kritik uyarı.
- **Backups run confined**: restic can write only to its work folders and the local repository (Linux Landlock).
  **Yedekleme kısıtlı çalışır**: restic yalnızca çalışma klasörlerine ve yerel depoya yazabilir (Linux Landlock).
- **Outgoing connections per site** (nftables): log unusual ports, or allow only web and mail.
  **Site bazında dışarı giden bağlantı kuralı** (nftables): alışılmadık portları kaydet ya da yalnızca web ve e-postaya izin ver.
- **Copy a site** (staging, or a change of domain): files and databases; WordPress is rewired and its addresses replaced.
  **Site kopyalama** (deneme ortamı ya da alan adı değiştirme): dosyalar ve veritabanları; WordPress yeni adrese uyarlanır.
- Fixed: restoring files from a backup could be refused because the site's user could not reach the archive.
  Düzeltildi: site kullanıcısı arşive erişemediği için yedekten dosya geri yükleme reddedilebiliyordu.
- **Separate Redis for sessions** next to each site's cache: nothing is evicted and a restart logs nobody out.
  **Oturumlar için ayrı Redis**: kayıt silinmez, yeniden başlatmada kimse oturumdan düşmez.
- **Single sign-on for billing systems**: `POST /api/v1/sites/{id}/sso` gives a one-use link for the site's manager (WHMCS "open panel").
  **Fatura sistemleri için tek tıkla giriş**: `POST /api/v1/sites/{id}/sso` site yöneticisi için tek kullanımlık bağlantı verir.
- Fixed: backups did not work on a fresh Ubuntu 24.04 server: restic was not installed, and the distribution's version is too old. The installer now installs restic 0.20.0 with a pinned checksum.
  Düzeltildi: temiz bir Ubuntu 24.04 sunucuda yedekleme çalışmıyordu (restic kurulmuyordu, dağıtımdaki sürüm de eskiydi). Kurulum artık doğrulanmış restic 0.20.0 kuruyor.
- **Page cache** for every PHP site: one switch, one button to empty it (*Cache*).
  Her PHP sitesi için **sayfa önbelleği**: tek anahtar, tek düğmeyle temizleme (*Cache*).
- **Maintenance mode, www redirect and extra domains** for every site (*Settings*).
  Her site için **bakım modu, www yönlendirmesi ve ek alan adları** (*Settings*).
- **ntfy notifications**: a push on your phone.
  **ntfy bildirimleri**: telefonunuza anlık bildirim.
- **Reset file permissions** with one button (site → Settings).
  Tek düğmeyle **dosya izinlerini sıfırlama** (site → Settings).
- **"Do these next"** on the dashboard: two-factor, HTTPS, firewall, backups and notifications, until each is done.
  Gösterge panelinde **"Sırada bunlar var"**: iki adımlı doğrulama, HTTPS, güvenlik duvarı, yedekler ve bildirimler; yapılan listeden düşer.
- **One-click sign-in to WordPress**, and a new install runs WP-Cron from a real timer.
  **WordPress'e tek tıkla giriş**; yeni kurulumda WP-Cron gerçek bir zamanlayıcıyla çalışır.
- **Rollback**: if a new version does not start, the previous programs and database come back.
  **Geri alma**: yeni sürüm açılmazsa önceki programlar ve veritabanı geri gelir.
- **PHP profiles**: *Maximum security*, *Balanced* and *Maximum performance* for each PHP version. Modules moved into a folding box, the override field to the side.
  **PHP hazır profilleri**: her PHP sürümü için *Maksimum güvenlik*, *Dengeli* ve *Maksimum performans*. Modüller açılır kutuya, override alanı yana taşındı.
- **Totals**: sites, users and subdomains on the dashboard and the sites page.
  **Genel sayılar**: gösterge panelinde ve siteler sayfasında site, kullanıcı ve alt alan adı sayısı.
- **`acpalius-cli doctor` and `repair`** (`--auto`, `--all --yes`): find and fix known breakages.
  **`acpalius-cli doctor` ve `repair`** (`--auto`, `--all --yes`): bilinen bozulmaları bulur ve onarır.
- **`acpalius-cli reset-password` and `setup-token`**.
  **`acpalius-cli reset-password` ve `setup-token`** komutları.
- **Firewall changes must be confirmed** within a minute, or the previous settings come back.
  **Güvenlik duvarı değişiklikleri** bir dakika içinde onaylanmazsa önceki ayarlar geri gelir.
- **Audit log as CSV** (*Events*).
  **Denetim kaydını CSV olarak indirme** (*Olaylar*).

### Changed · Değişenler

- **Automatic backups are set by the administrator only**; a site's users back up, download and restore.
  **Otomatik yedeği yalnızca yönetici ayarlar**; site kullanıcıları yedek alır, indirir ve geri yükler.
- **The Security page is split into tabs.**
  **Güvenlik sayfası sekmelere bölündü.**
- **Site sizes are counted on demand** at low priority, two at a time.
  **Site boyutları isteğe bağlı**, düşük öncelikle ve aynı anda en çok iki tane ölçülür.
- Cron tasks start with a random delay of up to 30 seconds.
  Zamanlanmış görevler en çok 30 saniyelik rastgele gecikmeyle başlar.

### Security · Güvenlik

- The first-run page opens only with the one-time token the installer prints.
  İlk kurulum sayfası yalnızca kurulumun yazdığı tek kullanımlık token ile açılır.
- A deleted site's user number is never given to a new site.
  Silinen sitenin kullanıcı numarası yeni siteye verilmez.
- The installer blocks unused network protocols and switches on automatic security updates.
  Kurulum betiği kullanılmayan ağ protokollerini engeller ve otomatik güvenlik güncellemelerini açar.

## [1.0.8] - 2026-12-16

### Added · Eklenenler

- **`acpalius-cli update`**: upgrades the server in place with the options of the install (kept in `/etc/acpalius/install.args`). Running the install command again still works.
  **`acpalius-cli update`**: sunucuyu kurulumdaki seçeneklerle yerinde günceller (seçenekler `/etc/acpalius/install.args` içinde). Kurulum komutunu yeniden çalıştırmak da hâlâ çalışır.
- **A welcome page for new sites** that tells what ACpalius is, with the logo, the forum and GitHub links; replace it with your own `index.html`.
  **Yeni siteler için karşılama sayfası**: ACpalius'un ne olduğunu anlatır; logo, forum ve GitHub bağlantıları var. Kendi `index.html` dosyanızla değiştirin.
- **Backups** (site → Backups, *Admin Area → Backups*): to the server's own disk, **Amazon S3** or **Cloudflare R2**, or all of them. Daily, weekly or monthly; everything, files only or databases only; inside a time window; the newest N kept and the oldest pruned (restic: incremental, deduplicated, encrypted). Back up now, **download**, or **restore in one click**; a safety copy is taken before every restore. Keep a copy of `/etc/acpalius/secret.key`: the repository password comes from it. Remote copies are not deleted when a site is deleted.
  **Yedekleme** (site → Backups, *Admin Area → Backups*): sunucunun kendi diskine, **Amazon S3**'e veya **Cloudflare R2**'ye, ya da hepsine. Günlük, haftalık veya aylık; her şey, yalnızca dosyalar veya yalnızca veritabanları; bir saat aralığında; en yeni N yedek tutulur, eskiler silinir (restic: artımlı, tekilleştirilmiş, şifreli). Şimdi yedekle, **indir** veya **tek tıkla geri yükle**; her geri yüklemeden önce bir güvenlik kopyası alınır. `/etc/acpalius/secret.key` dosyasının bir kopyasını saklayın: depo parolası ondan türetilir. Uzak kopyalar site silinince silinmez.
- **Malware scan with Linux Malware Detect** (*Admin Area → Security*, site → Security): scan every file, only what changed in the last days, or one folder. The administrator also sets a nightly scan of every site; a site's user scans their own site by hand. It only reports: nothing is moved, cleaned or deleted. The installer sets it up (`--without-maldet` skips it).
  **Linux Malware Detect ile zararlı yazılım taraması** (*Admin Area → Security*, site → Security): her dosyayı, yalnızca son günlerde değişenleri veya tek bir klasörü tarar. Yönetici ayrıca tüm siteler için gece taraması kurar; site kullanıcısı kendi sitesini elle tarar. Yalnızca rapor verir: hiçbir şey taşınmaz, temizlenmez veya silinmez. Kurulum betiği kurar (`--without-maldet` atlar).
- **PHP versions 7.0 to 8.5** (*Admin Area → Settings → PHP*): install any version from the panel, switch it on or off, or remove it. A version that sites use cannot be switched off or removed. Every version comes with the **ionCube Loader, switched off** until you turn it on. Versions without security fixes (before 8.3) are marked.
  **PHP 7.0 – 8.5 sürümleri** (*Admin Area → Settings → PHP*): her sürümü panelden kurabilir, açıp kapatabilir veya kaldırabilirsiniz. Sitelerin kullandığı sürüm kapatılamaz ve kaldırılamaz. Her sürüm **ionCube Loader ile gelir, siz açana kadar kapalıdır**. Güvenlik güncellemesi almayan sürümler (8.3'ten öncesi) işaretlenir.
- **Every PHP module is listed** for each version and can be switched on or off, not only ZIP and ionCube. A new version comes with the usual modules (gd, mbstring, intl, curl, redis, imagick and more).
  **Her PHP modülü listelenir** ve açılıp kapatılabilir; yalnızca ZIP ve ionCube değil. Yeni sürüm yaygın modüllerle gelir (gd, mbstring, intl, curl, redis, imagick ve daha fazlası).

### Changed · Değişenler

- **Cache** (Redis, Varnish) lives in a site's *Settings* only; the separate tab and menu entry are gone.
  **Önbellek** (Redis, Varnish) yalnızca sitenin *Settings* sayfasında; ayrı sekme ve menü girişi kalktı.
- **`sites.php_version` accepts any PHP branch** (migration 0025 swaps the column; no data is lost).
  **`sites.php_version` her PHP sürümünü kabul eder** (migration 0025 sütunu değiştirir; veri kaybolmaz).

### Removed · Kaldırılanlar

- **Cloudflare Email Routing** and the site *Email* tab. ACpalius has nothing to do with e-mail any more, except the optional SMTP channel for notifications.
  **Cloudflare Email Routing** ve sitenin *Email* sekmesi. ACpalius'un e-postayla işi kalmadı; yalnızca bildirimler için isteğe bağlı SMTP kanalı duruyor.

### Security · Güvenlik

- **The malware scanner runs as root over a site's files.** That is the one place the root daemon reads site folders. The folder is first checked as the site's own user to be a real folder, not a link, and the scan only reports. / **Zararlı yazılım tarayıcısı, sitenin dosyaları üzerinde root olarak çalışır.** Root daemon'un site klasörlerini okuduğu tek yer burası. Klasör önce sitenin kendi kullanıcısıyla gerçek bir klasör olduğu (bağ olmadığı) için denetlenir; tarama yalnızca rapor verir.
- **The ionCube loader is downloaded over HTTPS from ionCube** and has no separate checksum to verify. / **ionCube yükleyicisi ionCube'dan HTTPS ile indirilir**; doğrulanacak ayrı bir sağlama toplamı yoktur.


## [1.0.7] - 2026-12-16

### Added · Eklenenler

- **Only Cloudflare traffic** (site → Security): the site takes only requests that came through Cloudflare; direct hits on the server address get 403, the visitor's address is read from `CF-Connecting-IP`, and the Let's Encrypt challenge is let through. The address list is Cloudflare's own and ships with the release.
  **Yalnızca Cloudflare trafiği** (site → Güvenlik): site yalnızca Cloudflare üzerinden gelen istekleri alır; sunucu adresine doğrudan gelenler 403 alır, ziyaretçinin adresi `CF-Connecting-IP` başlığından okunur, Let's Encrypt denetimi geçirilir. Adres listesi Cloudflare'in kendi listesidir ve sürümle gelir.

### Changed · Değişenler

- **The database button signs straight in**: no password to type. The daemon makes a one-time login (120 seconds) for a manager user limited to that database; opening a database changes that manager user's password.
  **Veritabanı düğmesi doğrudan içeri alır**: parola yazılmaz. Daemon, yalnızca o veritabanıyla sınırlı bir yönetici kullanıcı için tek kullanımlık (120 saniye) giriş açar; veritabanını açmak o kullanıcının parolasını yeniler.
- **File manager**: the editor's Close button is red, and the file list no longer has an Edit button (right-click → Edit).
  **Dosya yöneticisi**: düzenleyicideki Kapat düğmesi kırmızı, dosya listesinde artık Düzenle düğmesi yok (sağ tık → Düzenle).

### Fixed · Düzeltilenler

- **E-mail routing said "reconnect" when the token only lacked a permission**: a 403 from Cloudflare now says which permissions the token needs (Zone Read, DNS Edit, Email Routing Rules Edit, and Account → Email Routing Addresses Edit) and that an IP filter must allow the server's IPv4 address.
  **E-posta yönlendirme, token yalnızca bir izinden yoksunken "yeniden bağlayın" diyordu**: Cloudflare'in 403'ü artık token'ın hangi izinlere ihtiyacı olduğunu söylüyor (Zone Read, DNS Edit, Email Routing Rules Edit ve Account → Email Routing Addresses Edit) ve IP süzgecinin sunucunun IPv4 adresine izin vermesi gerektiğini belirtiyor.

## [1.0.6] - 2026-12-16

### Fixed · Düzeltilenler

- **Cloudflare tokens limited to IPv4 addresses** are accepted: every request to Cloudflare now leaves over IPv4. Before, a server that preferred IPv6 was refused with "Cannot use the access token from location". / **IPv4 adresleriyle sınırlı Cloudflare token'ları** artık kabul ediliyor: Cloudflare'e giden her istek IPv4 üzerinden çıkıyor. Önceden IPv6'yı tercih eden sunucu "Cannot use the access token from location" ile reddediliyordu.

### Changed · Değişenler

- **The SSH login welcome** is the ACpalius banner with the panel address, the commands and the server's state (load, disk, memory, swap, processes, users, addresses). It is a script in `/etc/update-motd.d/` that reads the live state, so the address is right once the panel has a domain. Ubuntu's own notices are switched off. / **SSH giriş karşılaması** ACpalius afişi oldu: panel adresi, komutlar ve sunucunun durumu (yük, disk, bellek, takas, işlem, kullanıcı, adresler). `/etc/update-motd.d/` içinde canlı durumu okuyan bir betik; panele alan adı verilince adres de doğru çıkar. Ubuntu'nun kendi bildirimleri kapatıldı.

## [1.0.5] - 2026-12-16

### Fixed · Düzeltilenler

- **The "last task" card** no longer shows on every page of a site; only while a task runs or after it failed. / **"Son işlem" kartı** artık sitenin her sayfasında görünmez; yalnızca iş sürerken ya da başarısız olunca görünür.
- **Firefox "resend the form" prompt** after creating a database password: a page that shows a password once no longer reloads itself when the task ends. / Veritabanı parolası oluşturunca çıkan **Firefox "formu yeniden gönder" penceresi**: parolayı bir kez gösteren sayfa, iş bitince kendini yenilemez.
- **SSH/FTP page layout:** definition lists lost their browser indent; **the page width** now grows on wide screens. / **SSH/FTP sayfa düzeni:** tanım listelerinin tarayıcı girintisi kaldırıldı; **sayfa genişliği** geniş ekranda büyür.

### Changed · Değişenler

- **Database and FTP passwords have no strength rule**; a bar shows how strong the one you typed is. / **Veritabanı ve FTP parolalarında güç kuralı yok**; çubuk yazdığınız parolanın gücünü gösterir.
- **Caches** are one card: Redis and Varnish each have a switch, and a "Connection details" button (opens a dialog) appears next to the one that is on. / **Önbellek** tek kart: Redis ve Varnish'in ayrı anahtarı var, açık olanın yanında "Bağlantı bilgileri" düğmesi (pencere açar) çıkar.

### Added · Eklenenler

- **Header:** a Users link and a **search box** that looks through sites, accounts and every text of every page, including the help lines of settings. Results respect what the signed-in account may open. / **Üst menü:** Kullanıcılar bağlantısı ve siteleri, hesapları ve ayarlardaki yardım satırları dahil her sayfanın her metnini tarayan **arama kutusu**. Sonuçlar, giriş yapan hesabın açabildiği yerlerle sınırlıdır.
- **Site types:** WordPress, Static HTML and Reverse proxy next to PHP, chosen when the site is made. Each has its own OpenResty template (`templates/openresty/`, documented in English and Turkish for reuse by other CMSes). A static site and a proxy run no PHP service and show no Databases, Cache or Cron tabs. / **Site türleri:** PHP'nin yanında WordPress, Statik HTML ve Ters vekil; site oluşturulurken seçilir. Her birinin kendi OpenResty şablonu var (`templates/openresty/`, başka CMS'lerin kullanması için İngilizce ve Türkçe anlatıldı). Statik site ve vekil PHP servisi çalıştırmaz, Veritabanı, Önbellek ve Cron sekmelerini göstermez.
- **WordPress install card** on the dashboard of a WordPress site: title, admin user, email, password (generated and shown once if left empty) and multisite. WP-CLI runs as the site's own user and both passwords go through standard input, never the command line. The installer fetches WP-CLI with a pinned checksum. / **WordPress kurulum kartı:** başlık, yönetici adı, e-posta, parola (boş bırakılırsa üretilir ve bir kez gösterilir) ve çoklu site. WP-CLI sitenin kendi kullanıcısıyla çalışır, iki parola da komut satırına değil standart girdiye gider. Kurulum betiği WP-CLI'yı sabitlenmiş sağlama toplamıyla indirir.
- **Reverse proxy is for administrators only,** and the address must be a public `http(s)://host[:port]`: loopback, link-local and `localhost` are refused so a proxy cannot reach the panel or the cloud metadata address. / **Ters vekili yalnızca yöneticiler açar** ve adres genel bir `http(s)://sunucu[:port]` olmalı: loopback, link-local ve `localhost` reddedilir, böylece vekil panele ya da bulut üst veri adresine ulaşamaz.

## [1.0.4] - 2026-12-17

### Added · Eklenenler

- **Plain FTP** (Pure-FTPd, virtual users, TLS required by default): per-site accounts with a user name, password and one chosen folder of the site (or the whole project folder). Off until an administrator turns it on under Admin Area > Settings. / **Düz FTP** (Pure-FTPd, sanal kullanıcı, varsayılan TLS zorunlu): site başına kullanıcı adı, parola ve sitenin seçilen tek klasörüne (ya da projenin tamamına) erişen hesaplar. Yönetici Yönetim Alanı > Ayarlar'dan açana kadar kapalıdır.
- **Database user separate from the database name**, and **Adminer or phpMyAdmin** chosen by the administrator, with an "open the database manager" button always visible. / **Veritabanı kullanıcısı artık ad'dan ayrı**; yönetici **Adminer ya da phpMyAdmin** seçer ve "veritabanı yöneticisini aç" düğmesi her zaman görünür.
- **One-click SSL for the panel domain** (DNS must point to this server). / **Panel alan adı için tek tık SSL** (DNS bu sunucuyu göstermeli).

## [1.0.3] - 2026-12-17

### Fixed · Düzeltilenler

- **Browser error `Permission denied to access property "bind"`** from htmx on Firefox (a browser extension had set `window.onpopstate`): htmx now ignores it. / Firefox'ta htmx'ten gelen `Permission denied to access property "bind"` hatası (bir tarayıcı eklentisi `window.onpopstate` atamıştı): htmx artık bunu yok sayar.
- **After deleting a site** the page now goes to the site list instead of a 404. / **Site silinince** sayfa artık 404 yerine site listesine gider.
- **The project folder (`htdocs/<domain>`) can no longer be deleted or renamed** in the file manager; what is inside it still can. / Dosya yöneticisinde **proje klasörü (`htdocs/<alan-adı>`) artık silinemez ve yeniden adlandırılamaz**; içindekiler yine silinebilir.
- **Databases:** the list shows user and host, a password of your own choosing can be set when creating a database or replacing its password (empty still generates one). / **Veritabanları:** liste kullanıcıyı ve sunucuyu gösterir; veritabanı oluştururken ya da parolayı yenilerken kendi parolanızı verebilirsiniz (boş bırakırsanız yine üretilir).

### Added · Eklenenler

- **Database manager (Adminer)** in *Admin Area → Database engines*: off by default, one switch. It runs as its own unprivileged service on port 8871 with no access to your sites, and every database in a site's *Databases* tab gets an "Open the database manager" button with the server, user and database filled in. It is plain HTTP, so use it before you give the panel an HTTPS domain only if you accept that, and turn it off when done. / **Veritabanı yöneticisi (Adminer)**, *Admin Area → Database engines* altında: varsayılan kapalı, tek anahtar. Kendi yetkisiz servisi olarak 8871 portunda çalışır, sitelerinize erişimi yoktur; bir sitenin *Databases* sekmesindeki her veritabanında sunucu, kullanıcı ve veritabanı doldurulmuş "Veritabanı yöneticisini aç" düğmesi çıkar. Düz HTTP'dir; kullanmadığınızda kapatın.
- **Roles and permissions** (*Admin Area → Roles and permissions*): make roles such as "Staff", give them *View all sites* or *Manage all sites*, and give a user several of them; the permissions add up. Server pages, the vhost editor and API keys stay with administrators, and a role that only reads cannot open the file manager, logs or SSH keys. Making or changing a role asks for your password. / **Roller ve izinler** (*Admin Area → Roles and permissions*): "Personel" gibi roller oluşturun, *Tüm siteleri görüntüle* veya *Tüm siteleri yönet* izni verin, bir kullanıcıya birden fazla rol verin; izinler birleşir. Sunucu sayfaları, vhost düzenleyicisi ve API anahtarları yöneticilerde kalır; yalnızca okuyan rol dosya yöneticisini, günlükleri ve SSH anahtarlarını açamaz. Rol oluşturmak ya da değiştirmek parolanızı ister.

## [1.0.2] - 2026-12-16

### Added · Eklenenler

- **First-run setup page (`/setup`):** a fresh panel asks for the administrator's own user name and password. It closes for good once any account exists; the first account is created atomically, so two people racing get one winner. The installer no longer creates an administrator unless you pass `--admin NAME`. / **İlk kurulum sayfası (`/setup`):** yeni panel, yöneticinin kendi kullanıcı adını ve parolasını sorar. Herhangi bir hesap oluşunca kalıcı olarak kapanır; ilk hesap atomik oluşturulur, aynı anda deneyen iki kişiden yalnızca biri kazanır. Kurulum, `--admin AD` verilmedikçe artık yönetici oluşturmaz.
- **Site dashboard:** opening a site now lands on a dashboard with the site's details, memory, CPU, traffic this month, disk use, database sizes and live charts. The forms moved to the *Settings* tab. / **Site gösterge paneli:** bir siteyi açınca site bilgileri, bellek, işlemci, bu ayki trafik, disk kullanımı, veritabanı boyutları ve canlı grafiklerin olduğu bir panel karşılar. Formlar *Settings* sekmesine taşındı.
- **Optional root sign-in** (*Admin Area → Security*, off by default, not recommended): the server's `root` login and password sign in to the panel as an administrator. The daemon checks the password with the system's own checker, rate-limits wrong guesses, and nothing is stored. / **İsteğe bağlı root girişi** (*Admin Area → Security*, varsayılan kapalı, önerilmez): sunucunun `root` girişi ve parolası panele yönetici olarak girer. Parolayı daemon sistemin kendi denetleyicisiyle doğrular, yanlış denemeleri sınırlar, hiçbir şey saklanmaz.

### Changed · Değişenler

- The Redis connection details are shown in an information box, and the SFTP card is gone from *Settings* (it lives under SSH/FTP). / Redis bağlantı bilgileri bilgi kutusunda gösterilir; SFTP kartı *Settings*'ten kaldırıldı (SSH/FTP altında duruyor).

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
