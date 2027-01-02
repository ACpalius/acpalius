# Kurulum

## Gereksinimler

- **Boş** bir Ubuntu 24.04 LTS sunucu (amd64 veya arm64). Çalışan nginx ya da Apache olmamalı.
- SSH ile root erişimi.
- En az 6 GB boş disk, önerilen 2 GB bellek.

## Tek komut

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash
```

Panel imzalı, derlenmiş sürüm olarak indirilir; derleme yapılmaz (yalnızca `--from-source` derler, 5–15 dakika sürer). Kurulum günlüğü `/var/log/acpalius-install.log` dosyasındadır. Bitince ekrana şu adres yazılır:

```text
https://SUNUCU-IP:8870/setup?token=...
```

Panel kendi sertifikasını kullandığı için tarayıcı bir kez uyarır.

## Yönetici hesabı

Adresi tarayıcıda açın, kullanıcı adını ve 12–256 karakterlik parolayı kendiniz seçin. Sayfa hesap oluşunca kapanır; bağlantı bir saat sonra da geçersiz olur. Adresi kaybettiyseniz:

```bash
sudo acpalius-cli setup-token      # çıkan değeri /setup?token= sonuna ekleyin
```

## Seçenekler

| Seçenek | Anlamı |
|---|---|
| `--public-ip A.B.C.D` | NAT arkasındaki sunucuda genel IP'yi elle verir |
| `--minimal` | Yalnızca MariaDB ve Redis, CrowdSec olmadan |
| `--with-postgresql`, `--with-varnish` | Varsayılan kurulumda yoktur; burada ya da sonra *Yönetim Alanı → Bileşenler → Servis ayarları* altından tek tıkla ekleyin |
| `--php 8.4` | Yeni siteler için varsayılan PHP |
| `--admin AD` | Hazır yönetici hesabı; parola `/root/acpalius-admin.txt` içine yazılır |
| `--without-crowdsec`, `--without-redis`, `--without-mariadb` | İlgili bileşeni kurmaz |
| `--without-phpmyadmin`, `--without-ftp`, `--without-maldet` | İlgili aracı kurmaz |
| `--branch v1.4.20` | Belirli bir sürüm |

Uzaktan komutla: `... | sudo bash -s -- --minimal`

## Açılacak portlar

| Port | Ne için |
|---|---|
| 8870 | Panel (alan adı verilene kadar) |
| 80, 443 | Siteler |
| 8871 | Veritabanı yöneticisi (isteğe bağlı) |
| 21, 40000–40049 | FTP (isteğe bağlı) |

## Kaldırma

```bash
sudo acpalius-cli uninstall              # panel, tüm siteler, veritabanları ve kurulan paketler
sudo acpalius-cli uninstall --keep-data  # yalnızca panel
```

Silinen siteler geri gelmez; önce yedek alın.

## Disk sınırları
Sitelerin disk sınırı yalnızca `/home` dizininin bulunduğu disk kullanıcı kotasıyla bağlanmışsa çalışır. Kurulumdan sonra **Yönetim Alanı → Araçlar → Sunucu kurulumu** sayfasındaki **Disk kotalarını aç** düğmesine basın. Bu düğme ext4 için çalışır; XFS’te bağlama seçeneklerine `uquota` ekleyip yeniden başlatın (kök dosya sisteminde `rootflags=uquota` çekirdek seçeneği).
