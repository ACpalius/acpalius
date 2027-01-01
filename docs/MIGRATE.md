# Moving a site from another panel · Başka bir panelden site taşıma

## From the panel (CloudPanel)

*Admin Area → Move a server*: enter the old server's address, SSH port, user
(`root`) and password, compare the key it shows with the old server's, list the
sites, tick them and move. Every database CloudPanel records for a site goes with
it; database names, user names and passwords stay
as they were when the names are free here. New settings are written to the
site's `tmp/new-database.txt` (WordPress, `.env` and Symfony `DATABASE_URL`
are pointed at them). A progress bar shows each step; a site
can be skipped or retried, and the move cancelled. The old server is only read, apart from a database
dump that is removed once sent. The root move is tested against CloudPanel 2.5.4 on Ubuntu 24.04 (site list, files, every database). A site user cannot read CloudPanel's site list: sign in as root, or use the FTP move for the files. Check each site before
pointing DNS here.

*Yönetim → Sunucu taşı*: eski sunucunun adresini, SSH portunu, kullanıcısını
(`root`) ve parolasını yazın, gösterilen anahtarı karşılaştırın, siteleri
listeleyip seçin ve taşıyın. CloudPanel'in site için kayıtlı tuttuğu her
veritabanı taşınır; veritabanı adı, kullanıcı adı ve parola bu sunucuda boşta
ise aynı kalır. Yeni bilgiler sitenin `tmp/new-database.txt` dosyasına yazılır
(WordPress, `.env` ve Symfony `DATABASE_URL` kendiliğinden güncellenir).
İlerleme çubuğu her adımı gösterir; site atlanabilir, yeniden denenebilir, taşıma
iptal edilebilir. DNS'i çevirmeden her siteyi kontrol edin.
Root ile taşıma CloudPanel 2.5.4 / Ubuntu 24.04 üzerinde denendi (site listesi, dosyalar, tüm veritabanları). Site kullanıcısı CloudPanel'in site listesini okuyamaz: root ile bağlanın ya da dosyalar için FTP taşımayı kullanın.

## From Plesk (not yet tried on a real server)

*Admin Area → Move a server*, panel **Plesk**, sign in as `root`. What comes over:

| From Plesk | Here |
|---|---|
| Sites, files, PHP version | the same; files of `httpdocs` |
| MariaDB/MySQL databases | name, user and **password stay** when the names are free and the hash can be read; otherwise named `s<site>_db…` |
| Customer and reseller accounts | a site manager account with the **same password** (user name in lower case) |
| The site's system (FTP) user | FTP user `<siteuser>_ftp` with the **same password** |
| `.htaccess` in the web root | redirects and closed files become path rules; other lines are listed in the log |
| Additional FTP accounts | same folder, same password, named `<siteuser>_<old name>` |
| Cron jobs | PHP scripts, `artisan schedule:run`, `bin/console` and `wget`/`curl` of the site's own `.php` become scheduled tasks |

The panel runs no free command, so any other cron line is not turned into a
task: those lines are kept in `/home/<siteuser>/tmp/old-crontab.txt` to add by
hand. An FTP account whose folder is outside every site is listed, not made.
FTP has to be on here (Service settings).

Not moved: mail, DNS, SSL certificates (issue them here), PostgreSQL,
two-factor login. A password
that cannot be read is reported, never replaced silently. The reader follows
Plesk's published database schema but has **not been run against a Plesk
server**: try one site on a test server first.

*Yönetim → Sunucu taşı*, panel **Plesk**, `root` ile bağlanın. Siteler, dosyalar,
PHP sürümü ve MariaDB veritabanları taşınır. Müşteri hesapları, sitenin FTP
kullanıcısı ve veritabanı parolaları **değişmeden** gelir. Veritabanı adları ve
kullanıcıları boşta ise korunur; FTP kullanıcı adları değişir. `.htaccess` içindeki yönlendirme ve erişim engelleri
klasör kuralına çevrilir, diğer satırlar günlükte listelenir. E-posta, DNS, SSL
sertifikaları ve PostgreSQL taşınmaz.

Ek FTP hesapları aynı klasör ve parolayla `<siteuser>_<eski ad>` olarak gelir.
PHP betiği, `artisan schedule:run`, `bin/console` ve sitenin kendi `.php`
adresini `wget`/`curl` ile çağıran cron satırları zamanlanmış görev olur. Panel
serbest komut çalıştırmadığı için diğer satırlar
`/home/<siteuser>/tmp/old-crontab.txt` dosyasına yazılır; elle ekleyin. Hiçbir
sitenin içinde olmayan FTP klasörleri yalnızca listelenir. FTP'nin bu sunucuda
açık olması gerekir (Hizmet Ayarları).
**Gerçek bir Plesk sunucusunda henüz denenmedi**: önce test sunucusunda tek
siteyle deneyin.

## From cPanel (not yet tried on a real server)

*Admin Area → Move a server*, panel **cPanel**, sign in as `root`. Main, add-on
and subdomains come over with their files and PHP version. A database goes with
the site whose settings name it, the rest with the account's main domain. Each
cPanel account becomes a site manager account, and each of its sites gets an FTP
user `<siteuser>_ftp`; both keep the **account's password**, and databases keep
theirs. Additional FTP accounts and cron jobs come over as in the Plesk section
above. Not moved: mail, DNS, SSL certificates, PostgreSQL, stored procedures,
two-factor login.
The reader has **not been run against a cPanel server**: try one site first.

*Yönetim → Sunucu taşı*, panel **cPanel**, `root` ile bağlanın. Ana, ek ve alt
alan adları dosyaları ve PHP sürümüyle gelir. Her cPanel hesabı bir site
yöneticisi hesabı olur; hesabın parolası, FTP parolası ve veritabanı parolaları
**değişmez**. Ek FTP hesapları ve cron görevleri yukarıdaki Plesk bölümündeki
gibi taşınır. E-posta, DNS, SSL, PostgreSQL ve saklı yordamlar taşınmaz. **Gerçek bir cPanel sunucusunda henüz
denenmedi**: önce tek siteyle deneyin.

## By hand (any panel)

Bring two things to the new server: the site's web folder and a dump of its
database. On CloudPanel the folder is `/home/<user>/htdocs/<domain>`.

```bash
# on the old server
tar -C /home/USER/htdocs/example.com -czf site.tar.gz .
mariadb-dump --single-transaction DATABASE > site.sql

# on the ACpalius server, as root, after copying both files over
mkdir /root/incoming && tar -C /root/incoming -xzf site.tar.gz
acpalius-cli import example.com --files /root/incoming --sql site.sql --php 8.3
```

The command makes the site and its database, unpacks the files as the site's
user and loads the dump as the new database user. For WordPress it also writes
the new database settings into `wp-config.php`; for other applications it prints
them once. Then:

1. Check the *root directory* in the site's settings (`public` for Laravel and
   Symfony).
2. Try the site before switching DNS, through your own computer's `hosts` file.
3. Change the DNS record, then issue the certificate under *SSL/TLS*.

Cron tasks, extra PHP settings and certificates are not carried over.

---

İki şeyi yeni sunucuya getirin: sitenin web klasörü ve veritabanı dökümü.
CloudPanel'de klasör `/home/<kullanıcı>/htdocs/<alan adı>` yoludur.
Yukarıdaki komutları aynen kullanın; `acpalius-cli import` siteyi ve
veritabanını oluşturur, dosyaları sitenin kullanıcısıyla açar, dökümü yeni
veritabanı kullanıcısıyla yükler. WordPress'te `wp-config.php` kendiliğinden
güncellenir; diğer uygulamalarda yeni bilgiler bir kez ekrana yazılır. Sonra:

1. Site ayarlarında *kök dizini* denetleyin (Laravel ve Symfony için `public`).
2. DNS'ten önce kendi bilgisayarınızın `hosts` dosyasıyla siteyi deneyin.
3. DNS kaydını değiştirin, ardından *SSL/TLS*'den sertifika alın.

Zamanlanmış görevler, ek PHP ayarları ve sertifikalar taşınmaz.
