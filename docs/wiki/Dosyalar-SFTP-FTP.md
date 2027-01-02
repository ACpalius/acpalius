# Dosyalar, SFTP ve FTP

## Dosya Yöneticisi
Yükleme (sürükle-bırak), yeni dosya/klasör, düzenleme (kod düzenleyici, sözdizimi denetimi, bul-değiştir), indirme, yeniden adlandırma, kopyala/kes/yapıştır, izinler, **sıkıştır** ve **arşivden çıkar**, ada ya da içeriğe göre arama, gizli dosyaları gösterme, **sahipliği onar**. Tüm işlemler sitenin kendi kullanıcısıyla yapılır; site klasörünün dışına çıkılamaz. Büyük dosyalar için SFTP kullanın.

## Başka sunucudan içe aktarma
Dosya yöneticisinde **İçe aktar**: HTTP, HTTPS ya da FTP adresini yapıştırın, klasörü ve dosya adını seçin; dosyayı sunucu kendisi indirir, büyük dosya bilgisayarınızdan geçmez. Seçenekler: üzerine yaz, arşivi aç, zararlı yazılım taraması (sitenin yayın klasörü altında). İlerleme gösterilir ve indirme iptal edilebilir; sayfadan ayrılabilirsiniz. İndirme sitenin kullanıcısıyla yapılır; site başına bir, sunucuda en çok dört indirme çalışır.

## SFTP (önerilen)
**SSH/FTP** sekmesi → açık anahtarınızı (`.pub` satırı) ekleyin.

```bash
ssh-keygen -t ed25519            # bilgisayarınızda, anahtarınız yoksa
sftp SITE_KULLANICISI@SUNUCU-IP
```

Parola ile giriş kapalıdır; site kullanıcılarının kabuk (shell) erişimi yoktur.

## FTP
Varsayılan yol SFTP; FTP (her zaman TLS ile) istemcisi ya da eklentisi gerektirenler içindir. Yönetici **Yönetim Alanı → Ayarlar → FTP sunucusu**'ndan açar. Sitede **FTP hesabı ekle**: kullanıcı adı, parola, erişebileceği klasör (tüm proje ya da tek klasör). Şifreli bağlantı (FTP over TLS) her zaman zorunludur, düz FTP için bir anahtar yoktur. "Yeni parola" güçlü bir parola üretir ve bir kez gösterir. Pasif portlar: 40000–40049. Parola en az 12 karakter olmalıdır. En çok bağlantı, IP başına bağlantı ve boşta kalma süresi **Ayarlar → FTP sunucusu**'nda (ya da Servis ayarlarında) belirlenir; Pure-FTPd servisler listesinden başlatılıp durdurulabilir.
