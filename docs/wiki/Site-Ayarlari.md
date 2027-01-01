# Site ayarları

Site → **Ayarlar** sekmesi.

## Alan adı ayarları
**Kök dizin**: web sunucusunun sunduğu klasör (Laravel/Symfony için genelde `public`).

## Adresler ve bakım
- **www**: dokunma, `www`'yi ana ada yönlendir ya da ana adı `www`'ye yönlendir.
- **Ek alan adları**: her satıra bir ad; ziyaretçiyi bu siteye yönlendirir. Başka sitenin adı yazılamaz.
- **Bakımda**: ziyaretçiler bakım sayfası görür (503).

## Siteyi kopyala (yönetici)
Yeni bir alan adı yazın. Aynı ayarlarla yeni site açılır, **dosyalar ve veritabanları kopyalanır**. Deneme (staging) ortamı ya da alan adı değiştirmek için kullanın.

- WordPress'te veritabanı bilgileri ve site adresi kendiliğinden güncellenir.
- Diğer uygulamalarda Veritabanları sekmesinden yeni parola belirleyip ayar dosyanıza yazın.
- Alan adı değiştirmek: kopyalayın, deneyin, DNS'i çevirin, eski siteyi silin.

## Dışarı giden bağlantılar (yönetici)
Sitenin PHP kodu hangi portlara bağlanabilir:

| Seçenek | Davranış |
|---|---|
| Hepsine izin ver | Varsayılan |
| Alışılmadık portları kaydet | Engellemez, sistem günlüğüne yazar (`journalctl -k | grep acp-egress`) |
| Yalnızca web ve e-posta | 53, 80, 443, 465, 587 dışındakiler reddedilir |

Önce "kaydet" ile bir süre izleyin, sonra engelleyin.

## PHP ayarları
Sürüm, bellek, çalışma süresi, yükleme boyutu, giriş değişkeni sayısı ve izin listesindeki ek yönergeler. `php.ini` elle düzenlenmez.

## Kaynak sınırları
Sınırlar [İzolasyon](Izolasyon) sayfasında belirlenir; buradaki kart onları gösterir ve oraya götürür. Disk sınırı yalnızca `/home` kotalı bağlanmışsa uygulanır.

## Dosya izinlerini sıfırla
Klasörleri ve dosyaları güvenli izinlere döndürür.

## Askıya alma ve silme
**Siteyi askıya al**: dosyalar kalır, site yayından çıkar. **Siteyi sil**: onay için alan adını yazarsınız; geri alınamaz, önce yedek alın.
