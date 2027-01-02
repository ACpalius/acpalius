# Vhost hazır ayarları ve klasör kuralları

Site → **Vhost** sekmesi (yönetici). Editör sayfayı kaplar; sağ üstteki **Hazır ayarlar** düğmesi anahtarları ve klasör kurallarını açar. Dosyayı elle düzenlemeden en sık ayarları açarsınız; panel satırları doğru yere yazar ve yayına almadan denetler.

## Hazır ayarlar

**Güvenlik:** güvenlik başlıkları, HSTS, `xmlrpc.php` engeli, kamera/mikrofon/konumu kapatma, olmayan adresler 404 döndürsün (düz PHP siteleri; varsayılan kapalı), yalnızca olağan istek yöntemleri, trafik tüketen botları engelleme, resimlerin başka sitelerde gösterilmesini engelleme.

**Hız:** metin yanıtlarını sıkıştırma; tarayıcıların resim, stil ve betikleri bir ay saklaması (ters vekil ve Varnish arkasındaki sitelerde yoktur).

HSTS'i açmak, sertifikası olan sitede HTTPS yönlendirmesini de açar.

## Klasörler ve dosyalar

| Kural | Etkisi |
|---|---|
| Klasörü gizle | Klasör dışarıdan açılamaz |
| Dosyaya erişimi kapat | Tek dosya kapatılır |
| Klasöre parola koy | İçindeki PHP de korunur |
| Klasörü yalnızca tek adrese aç | Bir IP ya da ağ |
| Sayfayı veya dosyayı yönlendir | 301 ya da 302 |

## Elle düzenleme
Yalnızca sitenin kendi alan adı ve klasörleri için `server` blokları kabul edilir; `openresty -t` ile sınanır. Elle düzenliyken kök dizin ve PHP sınırları dosyayı değiştirmez. **Panelin ürettiği vhost'a dön** ile geri alınır.

## Hata sayfaları
400–509 hataları, askıdaki site ve tanınmayan alan adı için Türkçe/İngilizce sayfalar vardır. Sitenin kendi `error_page` satırları önceliklidir.
