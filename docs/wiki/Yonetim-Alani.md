# Yönetim Alanı

Yalnızca yöneticilere açıktır.

## Sunucu (Instance)
- **Genel bakış:** sistem servisleri (başlat, durdur, yeniden başlat, yeniden yükle). Panelin kendi servisleri yalnızca yeniden başlatılabilir. Canlı grafikler ve çalışan süreçler gösterge panelindedir.
- **Servis ayarları:** PHP (hazır profiller: maksimum güvenlik, dengeli, maksimum performans; modüller; yönergeler; sürüm kurma/kaldırma), MariaDB, PostgreSQL, Redis, OpenResty. Her alan aralık denetimlidir; ham ayar dosyası düzenlenmez. "Varsayılanlara dön" vardır.
- **Güncelleme:** kurulu sürüm, yeni sürüm denetimi, **Şimdi güncelle**, son güncellemenin günlüğü. Yeni sürüm açılmazsa eskisi geri gelir.

## Veritabanı motorları
Performans profili (düşük bellek / dengeli / yoğun trafik) ve veritabanı yöneticisi.

## Kullanıcılar ve roller
[Güvenlik ve kullanıcılar](Guvenlik-ve-Kullanicilar).

## Olaylar
Denetim kayıtları (CSV indirilebilir), arka plan işleri, sistem olayları.

## Yedekler
[Yedekleme](Yedekleme-ve-Tarama).

## Güvenlik
- **Güvenlik duvarı (nftables):** koruma düzeyi (temel, orta, azami, özel), ping, SYN seli koruması, SSH bağlantı sınırı, kurallar ve portlar.
- **CrowdSec:** engel süresi, izlenecek günlükler, tespit paketleri, asla engellenmeyecek ağlar, elle engelle / engeli kaldır. Giriş yapan yöneticinin adresi engellenmez.
- **Root girişi:** kapalıdır ve açılması önerilmez.
- **İki adımlı giriş** ve **API anahtarları**.

## Ayarlar
Sunucu adı ve saat dilimi, sunucu IP adresleri, panel alan adı ve SSL, FTP sunucusu, Let's Encrypt deneme kipi, **bildirimler** (Telegram, Discord, webhook, SMTP, ntfy) ve "Test gönder".

## Sunucu taşı
Eski CloudPanel sunucusunun adresini, SSH portunu, kullanıcısını ve parolasını yazın, anahtarını onaylayın, siteleri listeleyin ve seçtiklerinizi dosya ve veritabanlarıyla taşıyın. Parola saklanmaz. İlerleme çubuğu her adımı gösterir; site atlanabilir, yeniden denenebilir, taşıma iptal edilebilir. Gerçek bir CloudPanel'de henüz denenmedi: DNS'i çevirmeden siteleri kontrol edin.
