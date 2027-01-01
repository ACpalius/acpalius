# SSL, DNS ve Cloudflare

## Let's Encrypt
**SSL/TLS** sekmesi → doğrulama yöntemi:
- **80. portta bir dosya (HTTP-01):** alan adı sunucuyu göstermelidir.
- **Cloudflare DNS kaydı (DNS-01):** Cloudflare token'ı gerekir; **joker** (`*.ornek.com`) yalnızca bununla alınır.

"www'yu da ekle" seçeneği işaretli gelir; `www` adı sunucuya yönlenmiyorsa ya da sitede www ayarı kapalıysa işareti kaldırın ([Sorun giderme](Sorun-Giderme)). İlerleme çubuğu yüzdeyi ve aşamayı gösterir. Başarısız olursa ekrandaki `Let's Encrypt: ...` satırı gerçek nedeni söyler.

**Cloudflare proxy'si (turuncu bulut) arkasında:** Cloudflare hesabınız bağlıysa doğrulama DNS kaydıyla yapılır. Hesap yoksa sertifikasız site doğrulamayı 443'ten de yanıtlar; Cloudflare "Full (strict)" kipindeyse yine hesabı bağlamanız gerekir. Turuncu bulut açıkken ziyaretçi Cloudflare'ın sertifikasını görür. Panelin aldığı sertifika bitişine 30 gün kala kendiliğinden yenilenir, 12 saatte bir yeniden denenir; başarısız olursa sayfada ve bildirimlerde görünür, düğmeyle kendiniz de alabilirsiniz. Yüklediğiniz sertifika yenilenmez. Ardından **"HTTP isteklerini HTTPS'e yönlendir"** seçin.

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
