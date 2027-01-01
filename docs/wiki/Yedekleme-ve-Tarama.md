# Yedekleme ve zararlı yazılım taraması

## Yedek hedefi (yönetici)
**Yönetim Alanı → Yedekler**: **Bu sunucu (bir klasör)**, **AWS S3** ya da **Cloudflare R2**. Anahtarlar şifreli saklanır. **"Bu yeri dene"** ile sınayın. Yedekler restic ile şifreli ve artımlıdır. Sunucu dışı bir hedef mutlaka ekleyin.

Aynı sayfada otomatik yedek zamanlaması, saat aralığı ve her yerde tutulacak yedek sayısı ayarlanır.

## Sitenin yedeği
**Yedekler** sekmesi → **Şimdi yedekle** (dosyalar ve veritabanları / yalnızca biri). Her yedek için:
- **Geri yükle** — önce mevcut durumun güvenlik yedeği alınır.
- **İndirmeyi hazırla** — hazır dosya bir saat saklanır.
- **Sil**

Yeni sitede **Her gün otomatik yedekle** işaretli gelir (son beş yedek, bu sunucuda). Bu, sunucu dışı kopyanın yerini tutmaz.

## Gizli anahtarı saklayın
Yedek parolaları sunucunun gizli anahtarından türetilir. Sunucu dışında bir yerde saklayın:

```bash
sudo acpalius-cli secret-key export     # güvenli bir yere yazın
sudo acpalius-cli secret-key import     # yeni sunucuda
```

## Zararlı yazılım taraması
Linux Malware Detect: tüm dosyalar, son zamanda değişenler ya da tek klasör. Yönetici **gece taraması** kurabilir. Tek bir site de her gün taranabilir: eklerken ya da **Güvenlik** sekmesinde **Bu siteyi her gün tara** kutusunu işaretleyin; sunucunun tarama saatinde çalışır (değiştirilmediyse 03:00). Yalnızca rapor verir; hiçbir dosyayı silmez.

Başarısız gece taraması Olaylar'a yazılır, bildirim gönderir ve Sunucu kurulumunda uyarı verir. İşaretlenen dosyalar site sahibine de e-postayla bildirilir.
