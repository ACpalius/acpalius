# Sunucu sağlığı ve araçlar

**Yönetim Alanı → Araçlar** (yönetici). Buradaki işlerden hiçbiri kendiliğinden çalışmaz.

## Sunucu sağlığı
Sunucuyu eksik ya da yanlış ayarlar için tarar: yöneticilerin iki adımlı girişi, panel alan adı, güvenlik duvarı, zararlı yazılım taraması (başarısız son gece taraması dahil), veritabanı yöneticisi, root girişi, şifresiz FTP, Let's Encrypt deneme kipi, bildirim kanalı, yedekler ve sunucu dışı kopya, sitelerin HTTPS ve PHP sürümleri, disk kotası, sunucu adı, dolu disk, takas alanı, bekleyen yeniden başlatma ve güncellemeler.

Her maddede düzeltileceği yere bağlantı vardır. Takas alanı ve disk kotası tek düğmeyle açılır. Puan gösterge panelinde görünür. İlk girişte önerilen ayarlar bir pencerede açılır; **Bir daha gösterme** ile kapatılır.

## Güncelleme
Panel, kullandığı servisler (PHP, OpenResty, MariaDB, PostgreSQL, Redis, Varnish, CrowdSec, Pure-FTPd, OpenSSH, OpenSSL) ve işletim sistemi ayrı ayrı denetlenip güncellenir.

- Sunucu günde bir kez yenilik arar ve bildirim verir; düğmeye basmadan hiçbir şey kurulmaz.
- Yeni panel sürümü hemen görünmüyorsa **Güncellemeyi denetle**'ye basın (panel kendiliğinden 6 saatte bir sorar).
- İlerleme çubuğu, aşama ve canlı günlük gösterilir. Yeni sürüm açılmazsa eskisi geri gelir.
- **Sürüm notları** her sürümün ne getirdiğini gösterir.
- Otomatik güvenlik güncellemeleri açıksa sitelerin PHP deposu da kapsanır.
- Güncellemeden sonraki site yapılandırması yenilemesi yalnızca Olaylar sayfasına not düşer.

## Temizlik
İşaretlediklerinizi siler: 7 günden eski sistem günlüğü, indirilmiş paketler, 30 günden eski döndürülmüş günlükler, 3 günden eski geçici dosyalar, eski çökme raporları, alınmamış yedek indirmeleri. Silmeden önce boyutlar gösterilir. Siteler, veritabanları, yedekler ve panel verisine dokunulmaz.

## Diğerleri
[İzolasyon](Izolasyon) · [Sunucu taşı](Sunucu-Tasima) · [Yedekler](Yedekleme-ve-Tarama)
