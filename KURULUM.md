# ACpalius Kurulum Rehberi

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

Betik sırasıyla şunları yapar: gerekli paketleri kurar (OpenResty, PHP, MariaDB, Redis, nftables...), Rust'ı `/opt` altına alır, kaynağı `/opt/acpalius-src` içine çekip derler, servisleri kurup başlatır, ilk yöneticiyi oluşturur ve sağlık denetimi yapar. İlk derleme 5–15 dakika sürer. Tüm çıktı `/var/log/acpalius-install.log` dosyasına da yazılır.

### Depo hâlâ private ise

Depo özel olduğu sürece `raw.githubusercontent.com` adresi herkese açık değildir. GitHub'da `repo` okuma yetkili bir token ile:

```bash
export GITHUB_TOKEN=ghp_xxxxxxxx
curl -fsSL -H "Authorization: Bearer $GITHUB_TOKEN" \
  -H "Accept: application/vnd.github.raw" \
  https://api.github.com/repos/ACpalius/acpalius/contents/install-server.sh?ref=main \
  -o install-server.sh
sudo -E bash install-server.sh
```

Token kaynak deposunun adresine yazılmaz; yalnızca çekme sırasında kullanılır.

### Seçenekler

```bash
sudo ./install-server.sh --all                  # PostgreSQL + Varnish + CrowdSec de kurulur
sudo ./install-server.sh --php 8.4              # yeni siteler için varsayılan PHP 8.4
sudo ./install-server.sh --admin ali            # ilk yöneticinin adı (varsayılan: admin)
sudo ./install-server.sh --with-postgresql --with-crowdsec
sudo ./install-server.sh --without-redis --without-mariadb
sudo ./install-server.sh --branch panel-watchdog-quotas   # başka bir dal
sudo ./install-server.sh --help
```

Uzaktan tek komutla seçenek vermek için:

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash -s -- --all --admin ali
```

## Kurulumdan sonra

Betiğin sonunda yönetici adı ve **rastgele üretilmiş parola** ekrana yazılır. Aynı bilgi `/root/acpalius-admin.txt` dosyasındadır (izin `0600`). Girişten sonra parolayı değiştirip dosyayı silin.

Panel güvenlik için yalnızca **`127.0.0.1:8870`** üzerinde dinler, dışarıya açılmaz. Kendi bilgisayarınızdan bir SSH tüneliyle açın:

```bash
ssh -L 8870:127.0.0.1:8870 root@SUNUCU_IP
```

Sonra tarayıcıda `http://127.0.0.1:8870` adresine gidin. Panele alan adıyla (HTTPS) erişmek için: Admin Area → Settings → Panel Access.

Giriş parolasını unuttuysanız ya da 2FA kilitlendiyse sunucuda:

```bash
sudo acpalius-cli create-admin YENI_AD       # parola sorar
sudo acpalius-cli reset-2fa KULLANICI
```

## Güncelleme

Aynı komutu yeniden çalıştırmak yeterlidir: kaynağı çeker, derler, servisleri yeniden başlatır. Veriler (`/var/lib/acpalius/state.db`) ve siteler korunur. Mevcut bir yönetici varsa yenisi oluşturulmaz.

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
