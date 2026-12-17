# Siteler

## Liste
**Siteler** sayfasında alan adı ya da site kullanıcısında arayabilir, duruma, uygulamaya ve atanan kullanıcıya göre süzebilirsiniz. Durumlar: **Kuruluyor, Çalışıyor, Askıda, Başarısız**.

## Yeni site
**Siteler → Yeni site**

| Alan | Açıklama |
|---|---|
| Alan adı | `ornek.com` |
| Site türü | PHP sitesi, WordPress sitesi, Statik HTML sitesi, Ters vekil |
| Uygulama | Düz PHP, Laravel, Symfony (yalnızca PHP sitesinde) |
| Hedef adres | Yalnızca ters vekilde; yalnızca yönetici seçebilir |
| Site kullanıcısı | Boş bırakılırsa alan adından üretilir |
| Atanan kullanıcı | Siteyi yönetecek site yöneticisi (isteğe bağlı) |
| PHP sürümü | Kurulu ve açık sürümlerden |
| Bellek / İşlemci / Disk / Aylık aktarım | Kaynak sınırları. İşlemcide 100 = bir çekirdek |

Her site için otomatik olarak Linux kullanıcısı, PHP-FPM servisi, systemd kafesi ve web sunucusu ayarı oluşur. Dosyalar: `/home/<kullanıcı>/htdocs/<alan adı>/`.

Kurulum başarısız olursa site sayfasında **"Kurulumu yeniden dene"** düğmesi çıkar.

## Site sekmeleri

| Sekme | Ne yapılır |
|---|---|
| Gösterge paneli | Canlı işlemci/bellek, bu ayki trafik, disk, veritabanı boyutları |
| [Ayarlar](Site-Ayarlari) | Alan adı, PHP, sınırlar, kopyalama, askıya alma, silme |
| Vhost | (yönetici) Web sunucusu ayarını izin listesiyle düzenleme |
| [Veritabanları](Veritabani-ve-Onbellek) | MariaDB / PostgreSQL |
| [Önbellek](Veritabani-ve-Onbellek) | Redis, sayfa önbelleği, Varnish |
| [SSL/TLS](SSL-DNS-Cloudflare) | Sertifika |
| [DNS](SSL-DNS-Cloudflare) | Cloudflare kayıtları |
| [Güvenlik](Guvenlik-ve-Kullanicilar) | Parola koruması, IP kuralları, sıkılaştırma |
| [SFTP / FTP](Dosyalar-SFTP-FTP) | Anahtarlar ve FTP hesapları |
| [Dosya Yöneticisi](Dosyalar-SFTP-FTP) | Tarayıcıdan dosya işlemleri |
| Zamanlanmış Görevler | Aşağıda |
| [Yedekler](Yedekleme-ve-Tarama) | Yedek alma ve geri yükleme |
| Günlükler | OpenResty erişim/hata, PHP-FPM, PHP hataları |

## WordPress
WordPress türünde site açınca **WordPress kur** kartı gelir: site başlığı, yönetici adı, parola (boşsa üretilir ve **bir kez** gösterilir), e-posta, istenirse çoklu site. Kurulumdan sonra **"WordPress'e giriş yap"** düğmesi parola sormadan yönetime sokar. WP-Cron yerine gerçek bir zamanlanmış görev kurulur.

**Yedekle ve güncelle** önce veritabanını `tmp/wp-before-update.sql` dosyasına aktarır, sonra çekirdeği, eklentileri ve temaları günceller. Bir şey bozulursa bu dosyadan ya da bir [yedekten](Yedekleme-ve-Tarama) geri dönün.

## Zamanlanmış görevler
**Görev ekle**: tür (PHP betiği, Laravel `schedule:run`, Symfony konsol komutu), zamanlama (her dakika, 5 dakikada bir, saatlik, günlük, haftalık, özel cron ifadesi). **Şimdi çalıştır**, **Duraklat**, son çıkış kodu ve **Son çıktı** görülebilir.

## Günlükler
En yeni satırlar sondadır. Satır sayısı, düz metin süzgeci, otomatik yenileme ve **İndir (.log)**.
