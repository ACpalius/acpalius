# Güvenlik ve kullanıcılar

## Kullanıcılar
**Kullanıcılar → Yeni kullanıcı**: kullanıcı adı, parola, rol, en fazla site sayısı, atanan siteler. **Yetkiyi değiştir** ile sonradan düzenlenir.

## Roller
**Yönetim Alanı → Roller ve izinler**: özel rol açın (örn. Destek) ve "Tüm siteleri görüntüle" ya da "Tüm siteleri yönet" izni verin. Görüntüleme izni dosyaları, günlükleri ve SSH anahtarlarını açmaz.

## Müşteriye destek
- **Hesabına gir:** site yöneticisinin satırındaki düğme; 60 dakikalığına onun gördüğünü görürsünüz. Üstte uyarı çubuğu çıkar; **Çıkış yap** sizi kendi hesabınıza döndürür.
- **Tek kullanımlık destek bağlantısı:** parolanızı girip bağlantı oluşturun; bir saat içinde bir kez çalışır, istenirse tek IP'ye bağlanır. Bağlantı **sizin hesabınızı** açar, yalnızca güvendiğiniz kişiye verin.

İki yolda da yapılan değişiklikler denetim kaydına yapanın adıyla yazılır.

## Site güvenliği (Güvenlik sekmesi)
- **Parola koruması** (HTTP Basic Auth)
- **IP kuralları:** izin ver / engelle
- **Sıkılaştırma:** güvenlik başlıkları, HSTS, `xmlrpc.php` engeli
- **Yalnızca Cloudflare trafiği**

## Sistemin kendiliğinden yaptıkları
- Her site ayrı kullanıcı ve systemd kafesi; siteler birbirini ve paneli göremez.
- Panel root yetkisi olmadan çalışır.
- Tehlikeli değişikliklerde parola yeniden sorulur; passkey ekleme/kaldırma ve API anahtarı oluşturma da (iki adımlı kod ile).
- Kullanıcı silinince, yetkisi düşürülünce ya da sıfırlanınca erişimi geri alınır. 1.4.15'ten önce eklenen SSH anahtarları ve FTP hesapları ekleyen kişiye bağlı değildir; kullanıcı silerken elle kontrol edin.
- **Dosya bütünlüğü izleme:** panel programları, sshd, sudoers, cron ya da root anahtarları değişirse kritik uyarı. Değişiklik sizinse: `sudo acpalius-cli integrity accept`.
- Disk %85'te uyarır, %92'de eski geçici dosyaları temizler.
- Düşen servisler yeniden başlatılır.
