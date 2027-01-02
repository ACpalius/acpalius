# Yönetim Alanı

Yalnızca yöneticilere açıktır.

## Bileşenler
- **Genel bakış:** sistem servisleri (başlat, durdur, yeniden başlat, yeniden yükle). Panelin kendi servisleri yalnızca yeniden başlatılabilir. Grafikler gösterge panelinde ve **Sunucu sağlığı** sayfasındadır.
- **Servis ayarları:** PHP (hazır profiller: maksimum güvenlik, dengeli, maksimum performans; modüller; yönergeler; sürüm kurma/kaldırma), MariaDB, PostgreSQL, Redis, OpenResty. Her alan aralık denetimlidir; ham ayar dosyası düzenlenmez. "Varsayılanlara dön" vardır. PostgreSQL ve Varnish yeni kurulumda yoktur: bu sayfadaki tek düğme ikisinden birini kurar, bitince panel yeniden başlar.
- **Sunucuyu yeniden başlat:** *düzgün yeniden başlatma* (normalde bunu kullanın) ya da *sert sıfırlama* (yazılmamış veri kaybolabilir).

## Sunucu sağlığı, Yedekler, İzolasyon
Her birinin menüde kendi bağlantısı vardır: [Sunucu sağlığı](Sunucu-Sagligi-ve-Araclar) · [Yedekler](Yedekleme-ve-Tarama) · [İzolasyon](Izolasyon). [Güncellemeler](Sunucu-Sagligi-ve-Araclar) (panel, servisler ve Ubuntu paketleri) menünün altındaki fiş simgesinden açılır. Kaynak paketleri İzolasyon sayfasındaki profillerdir.

Güncelleme ve sunucu taşıma günlükleri sayfa açılınca gösterilmez. Geçmiş listesinde durur; kayda tıklayınca pencerede açılır, oradan indirebilir ya da silebilirsiniz.

## Araçlar
[Sunucu kurulumu, temizlik](Sunucu-Sagligi-ve-Araclar) · [Sunucu taşı](Sunucu-Tasima)

## Veritabanları
Performans profili (düşük bellek / dengeli / yoğun trafik) ve veritabanı yöneticisi.

## Kullanıcılar ve roller
[Güvenlik ve kullanıcılar](Guvenlik-ve-Kullanicilar).

## Olaylar
Üstteki zil son 5 olayı açar; **Hepsini gör** sayfaya götürür.

Tek sayfada sekmeler: sistem olayları, denetim kayıtları (CSV indirilebilir), arka plan işleri. Satıra tıklayınca ayrıntı açılır. Aynı uyarı sayaçlı tek satırdır; **Çözüldü olarak işaretle** eskileri soluklaştırır, yeniden olursa yeni sorun olarak görünür.

## Güvenlik
- **Güvenlik duvarı (nftables):** koruma düzeyi (temel, orta, azami, özel), ping, SYN seli koruması, SSH bağlantı sınırı, kurallar ve portlar.
- **CrowdSec:** güvenlik duvarı bileşeni (bouncer) engellenen adreslerin paketlerini düşürür. Engel süresi, izlenecek günlükler, tespit paketleri, asla engellenmeyecek ağlar, elle engelle / engeli kaldır, CrowdSec'i aç/kapat, **adres ara** (engelli mi bakın, engeli kaldırın, asla engellenmeyecekler listesine ekleyin). Giriş yapan yöneticinin adresi engellenmez.
- **Root girişi:** kapalıdır ve açılması önerilmez.
- **İki adımlı giriş** ve **API anahtarları**.

## Ayarlar
**Sunucu kimliği** (panelin alan adı da olan sunucu adı (hostname), SSL'i ve saat dilimi), sunucu IP adresleri, FTP sunucusu, Let's Encrypt deneme kipi, **bildirimler** (Telegram, Discord, webhook, SMTP, ntfy) ve "Test gönder", **DNS sunucuları** (Cloudflare, Google, Quad9 ya da kendiniz; yanıt gelmezse geri alınır).

SMTP ayarlıysa **site sahiplerine** kendi siteleri için e-posta gider: yenilenemeyen ya da 14 gün içinde bitecek sertifika, %90'a varan ya da dolan disk/aktarım sınırı, taramanın işaretlediği dosyalar. Her uyarı bir kez söylenir; sahibi olmayan sitede yöneticiye bildirilir.
