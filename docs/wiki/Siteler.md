# Siteler

## Liste
**Siteler** sayfasında alan adı ya da site kullanıcısında arayabilir, duruma, uygulamaya ve atanan kullanıcıya göre süzebilirsiniz. Durumlar: **Kuruluyor, Çalışıyor, Askıda, Başarısız**.

## Yeni site
**Siteler → Yeni site**

| Alan | Açıklama |
|---|---|
| Alan adı | `ornek.com` |
| Site türü | PHP sitesi, WordPress sitesi, Statik HTML sitesi, Ters vekil |
| Uygulama | Kendi yükleyeceğiniz uygulama için web sunucusu kuralları: Saf PHP, Laravel, Symfony, CPalius, WHMCS, OpenCart |
| Hedef adres | Yalnızca ters vekilde; yalnızca yönetici seçebilir |
| Site kullanıcısı | Alan adından kendiliğinden dolar (`google.com` → `google`); değiştirebilirsiniz |
| Atanan kullanıcı | Siteyi yönetecek site yöneticisi (isteğe bağlı) |
| PHP sürümü | Kurulu ve açık sürümlerden |
| İzlediği profil | Kaynak sınırları bir [izolasyon profilinden](Izolasyon) gelir; site yöneticisinin siteleri hesabın profilini alır |
| Her gün otomatik yedekle | İşaretli gelir: günlük yedek, son beşi, bu sunucuda |
| Bu siteyi her gün tara | İşaretsiz gelir: siteye günlük [zararlı yazılım taraması](Yedekleme-ve-Tarama) |

**Uygulama** hiçbir şey kurmaz (kurulumlar Site türü’nde ve [Hazır uygulamalar](#hazır-uygulamalar) bölümünde):

| Seçim | Kuralların yaptığı |
|---|---|
| CPalius | `public` klasörünü sunar; CMS sayfa önbelleğini PHP çalıştırmadan verir |
| WHMCS | `vendor`, `crons`, `attachments`, `downloads`, `templates_c` ve `configuration.php` kapalıdır; temiz adresler. WHMCS ayrıca ionCube Loader ister, panel bunu kurmaz |
| OpenCart | `system/storage` ve şablon dosyaları kapalıdır; SEO adresleri |

CPalius, WHMCS ve OpenCart **gerçek uygulamalarla henüz denenmedi**.

Her site için otomatik olarak Linux kullanıcısı, PHP-FPM servisi, systemd kafesi ve web sunucusu ayarı oluşur. Dosyalar: `/home/<kullanıcı>/htdocs/<alan adı>/`.

Kurulum başarısız olursa site sayfasında **"Kurulumu yeniden dene"** düğmesi çıkar.

## Site sekmeleri

| Sekme | Ne yapılır |
|---|---|
| Gösterge paneli | Canlı işlemci/bellek, bu ayki trafik, disk, veritabanı boyutları |
| [Ayarlar](Site-Ayarlari) | Alan adı, PHP, sınırlar, kopyalama, askıya alma, silme |
| [Vhost](Vhost-ve-Klasor-Kurallari) | (yönetici) Hazır ayarlar, klasör kuralları, elle düzenleme |
| [Veritabanları](Veritabani-ve-Onbellek) | MariaDB / PostgreSQL |
| [Önbellek](Veritabani-ve-Onbellek) | Redis, sayfa önbelleği, Varnish |
| [SSL/TLS](SSL-DNS-Cloudflare) | Sertifika |
| [DNS](SSL-DNS-Cloudflare) | Cloudflare kayıtları |
| [Güvenlik](Guvenlik-ve-Kullanicilar) | Parola koruması, IP kuralları, sıkılaştırma |
| [SSH/FTP](Dosyalar-SFTP-FTP) | Anahtarlar ve FTP hesapları |
| [Dosya Yöneticisi](Dosyalar-SFTP-FTP) | Tarayıcıdan dosya işlemleri |
| Zamanlanmış Görevler | Aşağıda |
| [Yedekler](Yedekleme-ve-Tarama) | Yedek alma ve geri yükleme |
| Günlükler | OpenResty erişim/hata, PHP-FPM, PHP hataları |

## WordPress
WordPress türünde site açınca **WordPress kur** kartı gelir: site başlığı, yönetici adı, parola (boşsa üretilir ve **bir kez** gösterilir), e-posta, istenirse çoklu site. Kurulumdan sonra **"WordPress'e giriş yap"** düğmesi parola sormadan yönetime sokar. WP-Cron yerine gerçek bir zamanlanmış görev kurulur.

**Yedekle ve güncelle** önce veritabanını `tmp/wp-before-update.sql` dosyasına aktarır, sonra çekirdeği, eklentileri ve temaları günceller. Bir şey bozulursa bu dosyadan ya da bir [yedekten](Yedekleme-ve-Tarama) geri dönün.

## Hazır uygulamalar
Joomla, Drupal, Laravel ya da Symfony, boş bir PHP 8.3+ sitesine kurulum sihirbazı açık kalmadan kurulur. **Gerçek sunucuda henüz denenmedi.**

## Zamanlanmış görevler
**Basit** (açılışta gelen): ne sıklıkla çalışacağını seçin, komutu yapıştırın. Her satıra bir komut, en çok 20; crontab satırı kendi zamanlamasını korur. Anlaşılanlar: `php betik.php …` (`artisan` ve `bin/console` da, site içindeki tam yollarla), başlıkları ve form verisiyle bir `http`/`https` adresini çağıran `curl` ya da `wget`, veya yalnızca adres. `>/dev/null 2>&1` gibi yönlendirmeler atılır, boru ve `$değişken` kabul edilmez. Satırda hangi sürüm yazarsa yazsın sitenin kendi PHP sürümü kullanılır. Başlıklar ve anahtarlar unit dosyalarına, günlüğe ve sayfaya yazılmaz.

**Gelişmiş**: görev türü, zamanlama ve argümanlar tek tek. **Şimdi çalıştır**, **Duraklat**, son çıkış kodu ve **Son çıktı** görülebilir.

## Günlükler
En yeni satırlar sondadır. Satır sayısı, düz metin süzgeci, otomatik yenileme ve **İndir (.log)**. **Sil**, seçili günlüğü boşaltır ve eski döndürülmüş kopyalarını siler (siteyi değiştirme yetkisi gerekir).
