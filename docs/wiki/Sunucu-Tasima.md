# Sunucu taşıma

**Yönetim Alanı → Araçlar → Sunucu taşı.** Başka bir sunucudaki siteleri dosya ve veritabanlarıyla buraya getirir. Eski sunucudan yalnızca okunur; tek istisna, gönderildikten sonra silinen geçici veritabanı dökümüdür.

## Kaynak panel

| Kaynak | Kullanıcı | Ne gelir | Durum |
|---|---|---|---|
| CloudPanel | `root` | Siteler, dosyalar, PHP sürümü, veritabanları | Okuma tarafı CloudPanel 2.5.4 / Ubuntu 24.04 üzerinde denendi |
| cPanel | `root` | Siteler, MariaDB veritabanları, müşteri ve FTP hesapları, cron | Gerçek sunucuda **denenmedi** |
| Plesk | `root` | Siteler, MariaDB veritabanları, müşteri ve FTP hesapları, cron | Gerçek sunucuda **denenmedi** |
| FTP / FTPS | FTP hesabı | Tek bir sitenin dosyaları; veritabanı gelmez | |

Panellere göre ayrıntılar: [Taşıma rehberi](https://github.com/ACpalius/acpalius/blob/main/docs/MIGRATE.md).

## Başlamadan önce

- Sitelerin kullandığı **PHP sürümlerini** burada kurun (Sunucu → Servis ayarları). Kurulu olmayan sürümdeki site taşınmaz.
- Eski sunucunun SSH portu yeni sunucunun IP'sine açık olmalı. Sağlayıcının kendi güvenlik duvarına da bakın (örneğin Contabo).
- SSH, root'un parolayla girişine izin vermeli.
- Bağlantıyı yeni sunucudan sınayın:

```bash
timeout 10 bash -c '</dev/tcp/ESKI-IP/22' && echo ACIK || echo ULASILAMIYOR
```

## Adımlar

1. Adres, SSH portu, kullanıcı ve parolayı yazıp **Bağlan**.
2. Gösterilen sunucu anahtarını eski sunucudakiyle karşılaştırın, **Doğru, siteleri listele**.
3. Okuma ayrı bir işte sürer; ilerleme çubuğu, geçen süre ve canlı günlük ekrandadır. Hata olursa tamamı gösterilir.
4. Siteleri işaretleyin. Veritabanı bulunamayan sitede adı kutuya elle yazabilirsiniz.
5. **Seçilen siteleri taşı.** Site atlanabilir, taşınamayan yeniden denenebilir, taşıma iptal edilebilir. Taşınmış siteler kalır.

Parola saklanmaz. Yalnızca işaretlediğiniz siteler taşınır.

## Geçmiş
Önceki taşımalar formun altında listelenir; kaydı açıp günlüğü okuyabilir, indirebilir ya da silebilirsiniz.

## Veritabanı ve uygulama ayarları

- Veritabanı adı, kullanıcı adı ve parola, bu sunucuda boşta ise **aynı kalır**. Doluysa yeni ad üretilir ve günlükte yazılır.
- Yeni bilgiler gerektiğinde sitenin `tmp/new-database.txt` dosyasına yazılır. WordPress, `.env` kullanan projeler ve Symfony `DATABASE_URL` (`.env.local`, `.env`) kendiliğinden güncellenir. Günlükte "put the new database settings into the application" görürseniz elle yazın.
- cPanel ve Plesk taşımalarında `.htaccess` içindeki yönlendirme ve erişim engelleri [klasör kurallarına](Vhost-ve-Klasor-Kurallari) çevrilir; anlaşılmayan satırlar günlükte listelenir. CloudPanel nginx kullandığı için `.htaccess` okunmaz.

## Taşıdıktan sonra

1. Kendi bilgisayarınızın `hosts` dosyasıyla her siteyi deneyin.
2. Laravel ve Symfony sitelerinde kök dizini (`public`) kontrol edin.
3. DNS'i çevirin, ardından [SSL sertifikası](SSL-DNS-Cloudflare) alın.

E-posta, DNS kayıtları, SSL sertifikaları, ek PHP ayarları ve PostgreSQL taşınmaz.
