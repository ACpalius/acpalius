# Komut satırı: `acpalius-cli`

`acpalius-cli`, ACpalius'un kabuk aracıdır. Sunucuda **root** olarak çalıştırın.
Panelin yaptığı işleri betikler için ve panelin açılmadığı gün için yapar.
Her komut `--help` ile açıklamasını verir.

```
acpalius-cli [--db YOL] [--socket YOL] <komut>
```

Site kullanıcılarının kendi komut satırı aracı yoktur: bir site kullanıcısı
panele ya da arka plan servisine hiçbir zaman ulaşamaz; bu bilinçli bir
tasarımdır. Site sahibinin yaptığı her şey panelden yapılır.

## Hesaplar

| Komut | Ne yapar |
|---|---|
| `acpalius-cli create-admin AD [--password-stdin]` | Panel yöneticisi oluşturur. Parolayı sorar veya standart girdiden okur. |
| `acpalius-cli users list` | Hesapları rolleri ve iki adımlı giriş durumuyla listeler. |
| `acpalius-cli users delete AD [--yes]` | Hesabı ve oturumlarını siler. Son yönetici silinemez. |
| `acpalius-cli reset-password AD [--password-stdin]` | Yeni parola koyar ve hesabın oturumlarını sonlandırır. |
| `acpalius-cli reset-2fa AD` | Hesabın iki adımlı girişini kapatır ve oturumlarını sonlandırır. |
| `acpalius-cli setup-token` | İlk kurulum sayfası (`/setup?token=...`) için tek kullanımlık yeni bir belirteç yazar. Yalnızca hiç hesap yokken çalışır. |

## Siteler

| Komut | Ne yapar |
|---|---|
| `acpalius-cli sites list` | Siteleri kullanıcıları ve durumlarıyla listeler. |
| `acpalius-cli sites delete ALANADI [--yes]` | Siteyi dosyaları, veritabanı ve Linux kullanıcısıyla siler. Önce sorar; `--yes` soruyu atlar. |
| `acpalius-cli sites lets-encrypt ALANADI [--no-www] [--dns] [--admin AD]` | Let's Encrypt sertifikası alır ve kurar; kendiliğinden yenilenir. Varsayılan olarak alan adı 80 numaralı portta bir dosyayla doğrulanır ve `www.ALANADI` da eklenir. `--dns`, yöneticinin bağlı Cloudflare hesabında TXT kaydıyla doğrular (Cloudflare proxy'si arkasında gerekir). Yöneticinin e-posta adresi olmalıdır. |
| `acpalius-cli sites install-certificate ALANADI --private-key DOSYA --certificate DOSYA` | Elinizdeki sertifikayı kurar. Sertifika dosyası zincirini de taşıyabilir. |
| `acpalius-cli import ALANADI --files KLASÖR [--sql DOSYA] [--php 8.3] [--memory 512]` | Başka sunucudan getirilmiş dosya ve SQL dökümünden site oluşturur. |

## Sunucu

| Komut | Ne yapar |
|---|---|
| `acpalius-cli health` | Arka plan servisini, `state.db`'yi, servisleri ve diski denetler. |
| `acpalius-cli doctor` | Bilinen bozuklukları arar. Hiçbir şey yazmaz. |
| `acpalius-cli repair [--auto] [--all --yes]` | Bayraksız yalnızca raporlar. `--auto` hiçbir şeyi kaybettirmeyen düzeltmeleri uygular. `--all --yes` üretilen tüm dosyaları da yeniden yazar; elle yapılan değişiklikler kaybolur. |
| `acpalius-cli rebuild-all` | Tüm sunucu ve site dosyalarını `state.db`'den yeniden yazar. |
| `acpalius-cli update [--check] [--force] [--ref ETİKET]` | Sunucuyu son sürüme getirir ve kurucuyu yeniden çalıştırır. `--check` yalnızca daha yeni sürüm olup olmadığını söyler. `--ref v1.4.8` başka bir etiket veya dala geçer. |
| `acpalius-cli uninstall [--keep-data]` | ACpalius'u kaldırır. **`--keep-data` verilmezse tüm siteler, tüm veritabanları, bu sunucudaki yedekler ve web sunucusu, PHP ve veritabanı paketleri silinir.** Önce sunucu adını yazmanızı ister. S3 ve R2 yedeklerine dokunulmaz. |
| `acpalius-cli upgrade-packages BİLEŞEN` | Bir bileşenin sistem paketlerini yükseltir ve servislerini yeniden başlatır. Bileşenler: `php`, `openresty`, `mariadb`, `postgresql`, `redis`, `varnish`, `crowdsec`, `ftp`, `ssh`, `openssl`. |
| `acpalius-cli restart-stale` | Yükseltmeyle değişmiş bir programı hâlâ çalıştıran sitelerin PHP'sini yeniden başlatır. |
| `acpalius-cli integrity check` | Kök yetkisini belirleyen izlenen dosyalardan hangilerinin değiştiğini söyler. |
| `acpalius-cli integrity accept` | Dosyaların şimdiki hâlini doğru kabul eder. |
| `acpalius-cli secret-key export` | Saklanan sırların ve yedeklerin bağlı olduğu anahtarı yazar. Sunucu dışında güvenli bir yerde saklayın. |
| `acpalius-cli secret-key import [--replace]` | Anahtarı standart girdiden okuyup kurar. `--replace` farklı bir anahtarın yerine koyar ve eskisini `secret.key.old` olarak saklar. |

İki komutu panelin kendisi kullanır ve `--help` çıktısında görünmez:
`server-import` (başka sunucudan site taşıma) ve `confine` (yedek programlarını
yalnızca yazmaları gereken yere yazacak biçimde çalıştırma).

## CloudPanel'den geliyorsanız

CloudPanel'in `clpctl` komutları ile `acpalius-cli` birebir örtüşmez. Her
`clpctl` komutunun ACpalius'ta nereye gittiği aşağıda.

### Root komutları

| `clpctl` | ACpalius'ta |
|---|---|
| `site:add:php`, `site:add:static`, `site:add:reverse-proxy` | Panelde: **Site ekle**. PHP, WordPress, statik ve ters vekil (reverse proxy) siteleri vardır. Dosya ve döküm varsa: `acpalius-cli import`. |
| `site:add:nodejs`, `site:add:python` | Panelde, uygulamanızın portuna bakan bir **reverse proxy** sitesi olarak. ACpalius sizin için Node.js veya Python sürümü kurmaz. |
| `site:delete` | `acpalius-cli sites delete ALANADI` |
| `site:install:certificate` | `acpalius-cli sites install-certificate ALANADI ...` |
| `lets-encrypt:install:certificate` | `acpalius-cli sites lets-encrypt ALANADI` |
| `db:add`, `db:export`, `db:import` | Panelde: sitenin **Veritabanları** ve **Yedekler** sekmeleri. Komut yok. |
| `db:show:master-credentials` | Komut yok. |
| `user:add` | Yönetici için `acpalius-cli create-admin AD`. Diğer roller panelden oluşturulur. |
| `user:delete` | `acpalius-cli users delete AD` |
| `user:list` | `acpalius-cli users list` |
| `user:reset:password` | `acpalius-cli reset-password AD` |
| `user:disable:mfa` | `acpalius-cli reset-2fa AD` |
| `cloudflare:update:ips` | Komut yok. Cloudflare adres listesi her sürümle gelir; yenilemek için paneli güncelleyin. |
| `cloudpanel:enable:basic-auth`, `cloudpanel:disable:basic-auth` | Komut yok. Panele kimin ulaşacağını güvenlik duvarıyla (**Güvenlik**) sınırlayın. |
| `vhost-templates:list`, `vhost-templates:import`, `vhost-template:add`, `vhost-template:view`, `vhost-template:delete` | Şablon yok. Vhost site türüne göre üretilir; hazır ayarlar ve klasör kuralları sitenin **Vhost** sekmesindedir, dosya orada elle de düzenlenebilir. |

### Site kullanıcısı komutları

| `clpctl` | ACpalius'ta |
|---|---|
| `db:export`, `db:import`, `db:show:credentials` | Panelde: sitenin **Veritabanları** sekmesi. |
| `varnish-cache:purge` | Panelde: sitenin **Önbellek** sekmesi (Önbelleği temizle). |
| `system:permissions:reset` | Komut yok. |
