# SSL, DNS ve Cloudflare

## Let's Encrypt
**SSL/TLS** sekmesi → doğrulama yöntemi:
- **80. portta bir dosya (HTTP-01):** alan adı sunucuyu göstermelidir.
- **Cloudflare DNS kaydı (DNS-01):** Cloudflare token'ı gerekir; **joker** (`*.ornek.com`) yalnızca bununla alınır.

"www'yu da ekle" seçeneği vardır. Sertifika kendiliğinden yenilenir; yenileme başarısız olursa sayfada ve bildirimlerde görünür. Ardından **"HTTP isteklerini HTTPS'e yönlendir"** seçin.

## Cloudflare Origin CA
Siteniz Cloudflare arkasındaysa uzun süreli (15 yıl, 1 yıl, 90 gün) Origin sertifikası oluşturup yükleyin. **Şifreleme modu** aynı sekmeden değiştirilir.

## Kendi sertifikanız
Zincir ve özel anahtarı (PEM) yapıştırın; panel denetleyip yükler.

## Cloudflare hesabı
**Hesap → Cloudflare hesabı**: API token'ınızı girin, **Doğrula ve kaydet**. Token şifreli saklanır ve yalnızca işlem yaptığınız sitenin bölgesinde kullanılır. Her kullanıcının kendi token'ı vardır.

Token izinleri: Zone:Read, DNS:Edit; SSL ve e-posta yönlendirme için ilgili izinler.

## DNS kayıtları
**DNS** sekmesi: kayıt ekleme, değiştirme, silme, proxy açma/kapama, Cloudflare ile eşitleme. MX için öncelik girilir.

## E-posta yönlendirme
ACpalius e-posta sunucusu çalıştırmaz. Cloudflare Email Routing ile adres açıp gerçek posta kutunuza iletebilirsiniz (hedef adres doğrulanmalıdır).

## Yalnızca Cloudflare trafiği
**Güvenlik** sekmesinden açılınca Cloudflare dışından gelen istekler reddedilir.
