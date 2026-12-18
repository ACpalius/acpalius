# ACpalius Kurulum Rehberi

[English](INSTALL.md) · **Türkçe**

ACpalius tek komutla kurulur. Sunucuda elle bir şey hazırlamanız gerekmez.

## Gerekenler

| | |
|---|---|
| İşletim sistemi | **Boş** Ubuntu 24.04 LTS (amd64 veya arm64). Üzerinde nginx/apache2 çalışmamalı. |
| Yetki | `root` (veya `sudo`) |
| Disk | En az 6 GB boş yer (derleme yer tutar) |
| Bellek | 2 GB önerilir. Daha azsa betik geçici 3 GB takas dosyası açar ve işi bitince siler. |
| Ağ | Sunucudan internete erişim (apt, GitHub, crates.io) |

## Kurulum (tek komut)

Sunucuya SSH ile bağlanın ve çalıştırın:

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash
```

Betik sırasıyla şunları yapar: gerekli paketleri kurar (OpenResty, PHP, MariaDB, PostgreSQL, Redis, Varnish, Pure-FTPd, CrowdSec, nftables), Rust'ı `/opt` altına alır, kaynağı `/opt/acpalius-src` içine çekip derler, servisleri kurup başlatır ve sağlık denetimi yapar (ilk yöneticiyi tarayıcıda siz oluşturursunuz). İlk derleme 5–15 dakika sürer. Tüm çıktı `/var/log/acpalius-install.log` dosyasına da yazılır.

### Kurulumun sonunda ne görürsünüz

Betik aynı SSH oturumunda panel adresini yazar:

```text
 Tarayıcınızda şu adresi açın:
        https://203.0.113.10:8870
```

- Adresi tarayıcıya yapıştırın. SSH tüneli gerekmez. Panel alan adı alana kadar kendi sertifikasını kullanır, tarayıcı bir kez uyarır: devam etmeyi seçin.
- **İlk sayfa yöneticiyi oluşturmanızı ister:** kullanıcı adını ve parolayı kendiniz seçersiniz. Hesap oluşunca bu sayfa kalıcı olarak kapanır; Kurulumun yazdığı adres tek kullanımlık bir token ile biter ve sayfayı yalnızca o adres açar; kaybettiyseniz `sudo acpalius-cli setup-token` çalıştırıp çıktısını `/setup?token=` sonuna ekleyin.
- Hazır bir hesap isterseniz `--admin AD` ile kurun: betik parola üretir, ekrana yazar ve `/root/acpalius-admin.txt` dosyasına (izin `0600`, yalnızca root) kaydeder.
- Her root SSH girişinde kısa bir hatırlatma panel adresini gösterir.
- İki adımlı giriş *Security* altından açılabilir.
- *Admin Area → Security* altında sunucunun `root` girişinin panele de girebilmesi için bir seçenek vardır. Varsayılan olarak kapalıdır ve **önerilmez**: root parolası tüm sunucunun anahtarıdır ve panele yazılmış olur.
- **Panele alan adı verilene kadar 8870 portunda kendinden imzalı sertifikayla HTTPS sunar.** Kısa süre içinde verin: *Admin Area → Settings → Panel Access* (Let's Encrypt yerleşiktir). Panel HTTPS'in arkasına geçer ve 8870 portu kapanır. Yerleşik güvenlik duvarı, panelin alan adı yokken 8870 portunu açık tutar; açmak sizi dışarıda bırakmaz.
- Sağlayıcınızın ağ güvenlik duvarı varsa TCP 8870 (ve siteler için 80 ile 443) portlarına izin verin. İsteğe bağlı veritabanı yöneticisi için 8871, FTP için 21 ve 40000-40049 portlarını da açın.

### Seçenekler

```bash
sudo ./install-server.sh --minimal              # yalnızca MariaDB ve Redis (PostgreSQL, Varnish, CrowdSec yok)
sudo ./install-server.sh --php 8.4              # yeni siteler için varsayılan PHP 8.4
sudo ./install-server.sh --admin ali            # ilk yöneticinin adı (varsayılan: admin)
sudo ./install-server.sh --without-postgresql --without-varnish
sudo ./install-server.sh --without-redis --without-mariadb
sudo ./install-server.sh --without-phpmyadmin --without-ftp --without-maldet
sudo ./install-server.sh --branch v1.2.1        # belirli bir sürüm (dal için --from-source gerekir)
sudo ./install-server.sh --help
```

Uzaktan tek komutla seçenek vermek için:

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash -s -- --minimal --admin ali
```

İsteğe bağlı bir bileşenin paket kaynağına ulaşılamazsa `--minimal` (veya ilgili `--without-…`) ile yeniden çalıştırın, bileşeni sonra ekleyin.

### Belirli bir sürümü kurma

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash -s -- --branch v1.2.1
```

## Kurulumdan sonra

```bash
acpalius-cli health                  # daemon, state.db bütünlüğü, servisler, disk
acpalius-cli doctor                  # bilinen bozulmaları arar, hiçbir şey yazmaz
acpalius-cli repair --auto           # güvenli olanları onarır
acpalius-cli reset-password KULLANICI # panel parolasını yeniler
acpalius-cli rebuild-all             # tüm ayarları state.db'den yeniden üretir
acpalius-cli create-admin AD         # yeni yönetici (parola sorar)
acpalius-cli reset-2fa KULLANICI     # kilitlenen kullanıcının iki adımlı girişini kapatır
```

`--admin` ile kurduysanız parolayı kaydedin, isterseniz `/root/acpalius-admin.txt` içinden silin. İki adımlı giriş, panelde *Security* altından açana kadar kapalıdır.

## Güncelleme

Sunucuda şunu çalıştırın:

```bash
sudo acpalius-cli update
```

Kurulumdaki seçenekleri hatırlar, yeni kaynağı çeker, derler ve servisleri yeniden başlatır. Kurulum komutunu yeniden çalıştırmak da aynı işi yapar. Veriler (`/var/lib/acpalius/state.db`) ve siteler korunur. Mevcut bir yönetici varsa yenisi oluşturulmaz.

## Gerçek sunucuda deneme listesi (Aşama 7.1)

1. Bir site oluşturun (Sites → Add Site).
2. **Cron Jobs** sekmesi: "Her 5 dk" önizlemesiyle bir `php_script` görevi ekleyin, "Şimdi Çalıştır"a basın. Sunucuda doğrulayın:
   ```bash
   systemctl list-timers 'acpalius-cron-*'
   systemctl status acpalius-cron-<site_user>-<id>.service
   systemd-analyze calendar "*-*-* *:00/5:00"
   ```
   Panelde son çalışma zamanı ve çıkış kodu görünmelidir.
3. **Logs** sekmesi: dört kaynağı (OpenResty erişim/hata, PHP-FPM, PHP hata) açın; 100/250/500 satır, süzme, otomatik yenileme ve `.log` indirmeyi deneyin.
4. Site Manager hesabıyla başka bir sitenin `/cron` ve `/logs` adresine gidin: `403` almalısınız.
5. Siteyi silin: `systemctl list-timers` içinde artık o siteye ait zamanlayıcı kalmamalıdır.

Sorun olursa `journalctl -u acpalius-daemon -e` ve `journalctl -u acpalius-web -e` çıktısını ve `/var/log/acpalius-install.log` dosyasını inceleyin.

## Disk kotası notu

Site disk limitleri için `/home` bölümünün `usrquota` ile bağlı olması gerekir. Değilse siteler yine kurulur, limit uygulanmaz ve yöneticiye bir kez uyarı gider.

## Kaldırma

Üretim sunucusunda önerilmez; test sunucusunu sıfırlamak için en temizi sunucuyu yeniden kurmaktır.

## Sorun giderme

- Kurulum günlüğü: `/var/log/acpalius-install.log`.
- Servis günlükleri: `journalctl -u acpalius-daemon -e` ve `journalctl -u acpalius-web -e`.
- "systemd is not running": ACpalius gerçek bir sunucu veya systemd'li bir sanal makine ister (düz konteyner olmaz). WSL'de `/etc/wsl.conf` içine `systemd=true` yazın.
- Panel açılmıyorsa: sağlayıcınızın güvenlik duvarında TCP 8870'e izin verin; sunucuda `acpalius-cli health` ve `ss -ltnp | grep 8870` çıktısına bakın.
- Giriş yapamıyorsanız: root olarak `acpalius-cli health` ile panelin çalışıp çalışmadığına bakın, gerekirse `acpalius-cli create-admin AD` ile yeni yönetici açın.
- Forum ve yardım: <https://www.cpalius.com/tr/forums/forum/acpalius>

## Panelde ilk adımlar

1. **Panel alan adı ve HTTPS:** *Admin Area → Settings → Panel Access*. A kaydı sunucuyu gösteren bir alan adı yazın ve SSL düğmesine basın. Panel HTTPS'in arkasına geçer, 8870 portu kapanır.
2. **Cloudflare'i bağlayın** (isteğe bağlı): *Zone → Zone → Read*, *Zone → DNS → Edit* izinleriyle bir API token oluşturun. IP adresiyle kısıtlarsanız sunucunun IPv4 adresine izin verin.
3. **Site oluşturun:** *Sites → Add site*, türü seçin (PHP, WordPress, statik, ters vekil).
4. **Veritabanı yöneticisi** (isteğe bağlı): *Admin Area → Database engines*, Adminer veya phpMyAdmin'i seçip açın. Sitenin *Databases* sekmesi sizi tek tıkla içeri alır. Panel HTTPS olana kadar 8871 portunda düz HTTP dinler.
5. **FTP** (isteğe bağlı): *Admin Area → Settings → FTP server*, sonra sitenin *SSH/FTP* sekmesinden hesap ekleyin. SSH anahtarlı SFTP her zaman açıktır.
