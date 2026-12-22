# Dosyalar, SFTP ve FTP

## Dosya Yöneticisi
Yükleme (sürükle-bırak), yeni dosya/klasör, düzenleme (kod düzenleyici, sözdizimi denetimi, bul-değiştir), indirme, yeniden adlandırma, kopyala/kes/yapıştır, izinler, **sıkıştır** ve **arşivden çıkar**, ada ya da içeriğe göre arama, gizli dosyaları gösterme, **sahipliği onar**. Tüm işlemler sitenin kendi kullanıcısıyla yapılır; site klasörünün dışına çıkılamaz. Büyük dosyalar için SFTP kullanın.

## SFTP (önerilen)
**SFTP** sekmesi → açık anahtarınızı (`.pub` satırı) ekleyin.

```bash
ssh-keygen -t ed25519            # bilgisayarınızda, anahtarınız yoksa
sftp SITE_KULLANICISI@SUNUCU-IP
```

Parola ile giriş kapalıdır; site kullanıcılarının kabuk (shell) erişimi yoktur.

## FTP
Varsayılan yol SFTP; FTP (her zaman TLS ile) istemcisi ya da eklentisi gerektirenler içindir. Yönetici **Yönetim Alanı → Ayarlar → FTP sunucusu**'ndan açar. Sitede **FTP hesabı ekle**: kullanıcı adı, parola, erişebileceği klasör (tüm proje ya da tek klasör). Şifreli bağlantı (FTP over TLS) varsayılan olarak zorunludur. Pasif portlar: 40000–40049.
