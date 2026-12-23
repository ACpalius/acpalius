# Moving a site from another panel · Başka bir panelden site taşıma

## From the panel (CloudPanel)

*Admin Area → Move a server*: enter the old server's address, SSH port, user
(`root`) and password, compare the key it shows with the old server's, list the
sites, tick them and move. Every database CloudPanel records for a site goes with
it; the new settings are written to the site's `tmp/new-database.txt` (WordPress
and `.env` projects are pointed at them). A progress bar shows each step; a site
can be skipped or retried, and the move cancelled. The old server is only read, apart from a database
dump that is removed once sent. The root move is tested against CloudPanel 2.5.4 on Ubuntu 24.04 (site list, files, every database). A site user cannot read CloudPanel's site list: sign in as root, or use the FTP move for the files. Check each site before
pointing DNS here.

*Yönetim → Sunucu taşı*: eski sunucunun adresini, SSH portunu, kullanıcısını
(`root`) ve parolasını yazın, gösterilen anahtarı karşılaştırın, siteleri
listeleyip seçin ve taşıyın. CloudPanel'in site için kayıtlı tuttuğu her
veritabanı taşınır; yeni bilgiler sitenin `tmp/new-database.txt` dosyasına
yazılır (WordPress ve `.env` kullanan projeler kendiliğinden güncellenir).
İlerleme çubuğu her adımı gösterir; site atlanabilir, yeniden denenebilir, taşıma
iptal edilebilir. DNS'i çevirmeden her siteyi kontrol edin.
Root ile taşıma CloudPanel 2.5.4 / Ubuntu 24.04 üzerinde denendi (site listesi, dosyalar, tüm veritabanları). Site kullanıcısı CloudPanel'in site listesini okuyamaz: root ile bağlanın ya da dosyalar için FTP taşımayı kullanın.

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
