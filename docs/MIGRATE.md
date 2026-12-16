# Moving a site from another panel · Başka bir panelden site taşıma

There is no automatic importer yet. A PHP or static site moves by hand in a few
minutes, from CloudPanel or anything else, and the old server stays as it was
until you switch DNS.

1. On the old server, make an archive of the site's web folder and a dump of its
   database. On CloudPanel the folder is `/home/<user>/htdocs/<domain>`.
2. Here, **Sites → Add site** with the same domain and PHP version.
3. Add your SSH key (*SFTP*), upload the archive into `htdocs/<domain>` and
   extract it in the *File Manager*.
4. **Databases → Add**, open the database manager and import the dump.
5. Put the new database name, user and password into the application's
   settings (`wp-config.php`, `.env`, …).
6. Try it before switching DNS: point only your own computer at the new server
   in its `hosts` file.
7. Change the DNS record, then issue the certificate under *SSL/TLS*.

Import only dumps and archives you trust: they are your application.

---

Henüz otomatik içe aktarma yok. PHP ya da statik bir site birkaç dakikada elle
taşınır; DNS'i değiştirene kadar eski sunucu olduğu gibi kalır.

1. Eski sunucuda sitenin web klasörünü arşivleyin, veritabanının dökümünü alın.
   CloudPanel'de klasör `/home/<kullanıcı>/htdocs/<alan adı>` yoludur.
2. Burada **Siteler → Site ekle**: aynı alan adı ve PHP sürümü.
3. SSH anahtarınızı ekleyin (*SFTP*), arşivi `htdocs/<alan adı>` içine yükleyip
   *Dosya Yöneticisi*'nde açın.
4. **Veritabanları → Ekle**, veritabanı yöneticisini açıp dökümü içe aktarın.
5. Yeni veritabanı adı, kullanıcısı ve parolasını uygulamanın ayarlarına yazın
   (`wp-config.php`, `.env`, …).
6. DNS'ten önce deneyin: yalnızca kendi bilgisayarınızın `hosts` dosyasında
   alan adını yeni sunucuya yönlendirin.
7. DNS kaydını değiştirin, ardından *SSL/TLS*'den sertifika alın.

Yalnızca güvendiğiniz döküm ve arşivleri içe aktarın: onlar uygulamanızdır.
