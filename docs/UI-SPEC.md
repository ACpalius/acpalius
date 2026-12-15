---

## 0. Rol, Hedef ve Kesin Kurallar

Sen bu projede **ACpalius** sunucu kontrol panelinin arayüz ve uçtan uca entegrasyon geliştiricisisin.
**Hedef:** OpenResty, PHP-FPM (8.3 / 8.4+), MariaDB, PostgreSQL ve site bazlı izole Redis üzerine kurulu ACpalius için; sade, sakin, kart tabanlı, yatay sekmeli ve **3 katmanlı tam izolasyona** sahip yönetim arayüzünü mevcut Rust backend (`acpalius-core`, `acpalius-daemon`, `acpalius-web`) üzerine kurmak.

### Kesin Kurallar
1. **Marka ve Lisans Özgünlüğü:** Başka hiçbir panelin adı, logosu, SVG ikonu veya HTML/CSS/JS kodu kopyalanmaz. ACpalius'un kendi kırmızı-beyaz marka kimliği (`assets/logo.png`, `assets/ikon.png`) ve MIT lisanslı ikon seti (Tabler Icons / Lucide) kullanılır.
2. **Teknoloji Yığını (`CLAUDE.md` ile Tam Uyum):**
   - Backend & Şablonlar: **Rust + Axum + Askama** (compile-time checked templates) + **HTMX + Alpine.js**.
   - Varlık Gömme: Tüm CSS, JS, font ve ikon dosyaları **`rust-embed`** ile `acpalius-web` tek binary içine gömülür. Sunucuda Node.js, npm veya harici CDN **kullanılmaz**.
   - Grafikler & Editör: Ticari lisanslı kütüphane (Highcharts vb.) **kullanılmaz**. Grafikler için açık kaynak **uPlot** veya **Apache ECharts**, Vhost ve File Manager kod editörü için **CodeMirror 5** kullanılır (CodeMirror 6 bir paketleyici gerektirdiği için kullanılmaz).
3. **Design Token Disiplini:** Tüm renkler, boşluklar, gölgeler ve yarıçaplar **CSS değişkenleri** (`tokens.css`) üzerinden gelir. Bileşen CSS'inde sabit hex kodu yazılmaz.
4. **Önce Kabuk ve Bileşenler, Sonra Ekranlar:** Bir ekran, bileşen kütüphanesinde tanımlı olmayan bir stil icat edemez.
5. **Mevcut Backend Bağlantısı:** Faz 1–3.5 kapsamında yazılmış mevcut Axum rotaları, SQLite (`state.db`) sorguları ve `DaemonRequest` IPC komutları doğrudan kullanılır; sahte/fixture veri bırakılmaz, yeni gereken sistem işlemleri için `acpalius-core` ve `acpalius-daemon` içine gerçek tipli IPC komutları eklenir.
6. **Çoklu Dil (`i18n`):** Tüm arayüz metinleri çeviri anahtarı ile yazılır (**Türkçe `tr`** ve **İngilizce `en`**).
7. **Güvenlik Kırmızı Çizgileri (`CLAUDE.md`):**
   - `acpalius-web` asla `root` çalışmaz; sistem işlemlerini yalnızca `acpalius-daemon` tipli IPC istekleriyle yapar. Tipli istek kuralı ve onaylı istisnaları `CLAUDE.md` içindedir ve bu dokümandan önce gelir.
   - Asla `sh -c` veya `bash -c` kullanılmaz.
   - Site kullanıcılarının shell'i `/usr/sbin/nologin` olur; yalnızca SSH Public Key ile Chroot SFTP kullanılır (ProFTPD ve parola girişi yasaktır).
   - Tüm siteler `/home/<site_user>/` kafesinde yaşar (CloudPanel dizin yapısıyla uyum); proje `htdocs/<domain>/` altındadır. Varsayılan webroot proje dizininin kendisi (Laravel ve Symfony için `public`) olur.

8. **Altyapı ve Yollar (`CLAUDE.md`):**
   - Web sunucusu yalnızca **OpenResty**'dir (Nginx paketi kurulmaz).
   - PHP-FPM'e yalnızca **Unix soketi** ile bağlanılır, TCP port kullanılmaz; her sitenin kendi FPM servisi ve soketi vardır.
   - `/home/<site_user>` root sahipliğinde (`0755`) SFTP chroot'udur; altında `htdocs/<domain>/`, `tmp/`, `logs/` bulunur. `/srv/sites` yapısı terk edilmiştir.
9. **Tema:** Ana ve tek tema açık (kırmızı-beyaz) temadır.

---

## 1. Global Sayfa Kabuğu ve 3 Katmanlı İzolasyon

ACpalius arayüzü birbirine karışmayan **3 ayrı alandan** oluşur:
1. **Kullanıcı Alanı (`layout-main` — `/`, `/sites`):** Sunucu izleme (`Dashboard`) ve site listesi (`Sites`).
2. **Site Alanı (`layout-main` + Site Kabuğu — `/sites/{id}/...`):** Bir siteye tıklandığında açılan, diğer sitelerden tamamen yalıtılmış yönetim ekranı.
3. **Yönetim Alanı (`layout-admin` — `/admin/...`):** Yalnızca `Admin` rolünün erişebildiği, sol menülü sistem ve sunucu yönetim konsolu.

### 1.1 `layout-main` — Kullanıcı ve Site Alanı

```
┌──────────────┬───────────────────────────────────────────────┬─────┬──────────────┬────────┐
│  LOGO (235)  │  Dashboard   Sites                            │ TR  │ ⚙ Admin Area │ (●) ▾ │  ← header 75px
├──────────────┴───────────────────────────────────────────────┴─────┴──────────────┴────────┤
│                                                                                           │
│                 ┌──────────── container max-width 1200px, ortalı ────────────┐            │
│                 │  sayfa içeriği                                              │            │  ← body bg
│                 └─────────────────────────────────────────────────────────────┘            │
│                                                                                           │
├───────────────────────────────────────────────────────────────────────────────────────────┤
│           [Dil seçici ▾]   Docs | GitHub | Releases | © 2026 ACpalius  v0.1.0             │  ← footer 52px, fixed-bottom
└───────────────────────────────────────────────────────────────────────────────────────────┘
```

* **Header (`<header class="app-header">`, yükseklik `75px`):**
  * Arka plan `--surface`, alt çizgi `1px solid --border-strong`, hafif alt gölge.
  * **Logo hücresi:** Genişlik `235px`, `padding-left: 20px`, sağında `1px solid --border` dikey ayraç. İçinde `assets/logo.png` (~155×31 px).
  * **Ana linkler (`Dashboard`, `Sites`):** `font-size: 16px; font-weight: 700; color: var(--text-subtle); line-height: 75px; padding: 0 15px; margin-left: 10px`. Aktif ve hover durumunda `var(--primary)` (`#c70e2d`).
  * **Sağ blok:** Yatay liste; her öğe `height: 75px; line-height: 75px; border-left: 1px solid var(--border); padding: 0 22px`:
    1. Hızlı dil değiştirici (`TR` / `EN`)
    2. **`Admin Area`** butonu (ikon + metin; **yalnızca `Admin` rolündeki kullanıcılara görünür**, `Site Manager` rolü bu butonu görmez)
    3. Kullanıcı avatarı (`35×35` yuvarlak baş harf rozeti) + açılır menü (`220px`: **Account Settings**, **2FA Security**, **Logout**)
* **Footer (`fixed-bottom`, `52px`):** Beyaz zemin, `border-top: 1px solid var(--border-strong)`, ortalı. İçerik: dil `<select>`, `Docs | GitHub | MIT License | © 2026 ACpalius` ve sürüm numarası. İçeriğin footer altında kalmaması için `main` alanında `padding-bottom: 68px`.
* **Container:** `max-width: 1200px; margin: 0 auto; padding: 0 16px`.

### 1.2 `layout-admin` — Admin Area (Sistem Yönetim Konsolu)

```
┌──────────────┬────────────────────────────────────────────────────────┬─────┬─────┬────────┐
│  LOGO (235)  │  IPv4: x.x.x.x · OS: Ubuntu 24.04 · Hostname · TZ      │ 🔔  │ TR  │ (●) ▾  │  ← header 75px
├──────────────┼────────────────────────────────────────────────────────┴─────┴─────┴────────┤
│ ‹ Back to    │  Sayfa Başlığı (h1 28px)                      [Sağ üst aksiyon butonu]      │
│   Sites      │  ┌ alt sekmeler (varsa) ─────────────────────────────────────────┐          │
│ ──────────── │  └───────────────────────────────────────────────────────────────┘          │
│ Instance     │  ┌ kart ─────────────────────────────────────────────────────────┐          │
│ Databases    │  │                                                                │          │
│ Users        │  └───────────────────────────────────────────────────────────────┘          │
│ Events       │                                                                             │
│ Backups      │                                                                             │
│ Security     │                                                                             │
│ Settings     │                                                                             │
└──────────────┴─────────────────────────────────────────────────────────────────────────────┘
```

* **Üst Bilgi Şeridi:** Header'daki ana linkler yerine sağa yaslı kompakt sunucu özeti gösterilir: `IPv4 · OS · Hostname · Timezone · CPU · RAM`. Sağ blokta `Admin Area` yerine **İşler / Bildirim Zili** (aktif arka plan işleri `jobs` sayacı) bulunur.
* **Sol Menü (Sidebar):** Genişlik `235px` (logo hücresiyle tam hizalı), arka plan `var(--sidebar-bg)`, `border-right: 1px solid var(--border-strong)`, tam yükseklik:
  * En üstte **`‹ Back to Sites`** linki (`/` veya `/sites` dönüşü).
  * Menü sırası: **Instance** · **Database Engines** · **Users** · **Events** · **Backups** · **Security** · **Settings**.
  * Aktif öğe: `background: var(--sidebar-active); border-left: 3px solid var(--primary); color: var(--primary); font-weight: 600`.
* **İçerik Alanı:** Sidebar'ın sağında akışkan genişlik (`padding: 0 24px 68px 24px`).

---

## 2. Design Token'ları (`tokens.css`)

ACpalius kırmızı-beyaz kurumsal kimliğine göre tanımlanmış tek renk ve ölçü kaynağı:

```css
:root {
  --font-sans: "Inter", -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
  --font-mono: "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
  --fs-base: 15px;
  --fs-sm: 13.5px;
  --fs-xs: 12px;

  /* Yüzeyler */
  --bg-page: #f8f9fa;          /* Ana sayfa zemini */
  --surface: #ffffff;          /* Header, kart, sekme çubuğu, footer */
  --surface-muted: #fbfcfd;    /* Tablo thead ve ikincil alanlar */
  --sidebar-bg: #f3f4f6;       /* Admin sidebar */
  --sidebar-active: #fce8ec;   /* Admin sidebar aktif öğe zemini */

  /* Metinler */
  --text: #1f2937;
  --text-strong: #111827;      /* Sayfa başlığı h1 */
  --text-heading: #1f2937;     /* Kart başlığı */
  --text-link: #374151;
  --text-muted: #6b7280;       /* Yardım metinleri */
  --text-subtle: #9ca3af;      /* Header pasif linkler, bilgi şeridi etiketleri */
  --text-tab: #4b5563;
  --th-text: #6b7280;          /* Tablo başlıkları */

  /* Çizgiler & Formlar */
  --border: #eaecef;
  --border-strong: #dfe3e8;
  --border-card: rgba(17, 24, 39, 0.1);
  --input-border: #d1d5db;
  --input-disabled: #f3f4f6;

  /* ACpalius Marka Kırmızısı */
  --primary: #c70e2d;          /* Ana marka rengi, aktif sekme çizgisi, linkler */
  --primary-soft: #fdf2f4;     /* Hafif kırmızı vurgu zemini */
  --btn-primary: #c70e2d;
  --btn-primary-hover: #a50b25;
  --btn-gray: #e5e7eb;
  --btn-gray-hover: #d1d5db;
  --btn-gray-text: #374151;
  --danger: #dc2626;
  --danger-hover: #b91c1c;

  /* Durum Renkleri */
  --ok: #16a34a;
  --warn: #d97706;
  --err: #dc2626;
  --info: #2563eb;

  /* Ölçüler */
  --radius: 6px;
  --radius-input: 5px;
  --radius-badge: 4px;
  --shadow-card: 0 1px 3px rgba(16, 24, 40, 0.06), 0 1px 2px rgba(16, 24, 40, 0.04);
  --header-h: 75px;
  --sidebar-w: 235px;
  --container: 1200px;
}
```

---

## 3. Bileşen Kütüphanesi

Tüm ekranlarda yalnızca aşağıdaki standart bileşenler kullanılır:

| Bileşen | Spesifikasyon |
|---|---|
| **Page Header** | `display: flex; justify-content: space-between; align-items: center; margin: 22px 0`. Solda `h1` (`28px`, `700`, `--text-strong`), sağda opsiyonel aksiyon butonu (ör. `+ ADD SITE`). |
| **Card** | `background: var(--surface); border: 1px solid var(--border-card); border-radius: var(--radius); box-shadow: var(--shadow-card); margin-bottom: 24px`. Kart içine ikinci bir kart konmaz (File Manager çift paneli hariç). |
| **Card Header** | `padding: 18px 24px; font-size: 17px; font-weight: 600; color: var(--text-heading); border-bottom: 1px solid var(--border)`. Varyantlar: (a) düz başlık; (b) `flex space-between` + alt meta satırı (ör. `Socket: /run/acpalius-redis/site_1.sock`); (c) **switch'li başlık** (ör. Redis Cache, Varnish Cache, HTTP Basic Auth) + sağda gri aksiyon butonu (`Flush Cache` / `Purge Cache`). |
| **Card Form** | `padding: 22px 24px`. Satırlar 2 kolonlu grid veya tam genişlik. **Kaydet butonu her kartın kendi formundadır ve sağa yaslıdır.** Her kart bağımsız bir `<form>` ve bağımsız CSRF token'ı taşır. |
| **Input / Select** | Yükseklik `40px`, `font-size: 15px; padding: 8px 14px; border: 1px solid var(--input-border); border-radius: var(--radius-input)`. Focus durumunda border rengi `var(--primary)` olur. |
| **Form Help Text** | Input altında `13px`, `var(--text-muted)`. Canlı yol önizlemesi `<span>` ile güncellenir (ör. `/home/ornek/htdocs/ornek.com/` + `public`). |
| **Generate Password** | Parola input'unun altında `13px`, `var(--primary)` linki; tıklandığında 24 karakterlik kriptografik güçlü parola üretip input'a yazar. |
| **Butonlar** | `btn-lg` (`padding: 10px 26px`, form kaydet), `btn-md` (`padding: 7px 18px`, kart aksiyonları), `btn-sm` (`padding: 4px 12px`, tablo satır aksiyonları). Renkler: `btn-primary` (ACpalius kırmızısı), `btn-gray`, `btn-white`, `btn-danger`. |
| **Sekme Çubuğu (Tab Bar)** | `background: var(--surface); border: 1px solid var(--border-strong); border-radius: var(--radius); margin-bottom: 24px`. Yatay liste; her sekme gerçek bir URL bağlantısıdır. **Aktif sekme:** `color: var(--primary); font-weight: 600; border-bottom: 3px solid var(--primary)`. |
| **Tablo (`card-table`)** | Kart içinde kenar boşluksuz (`padding: 0`). `thead th`: `background: var(--surface-muted); color: var(--th-text); font-size: 12.5px; font-weight: 700; text-transform: uppercase; padding: 14px 24px`. `td`: `padding: 15px 24px; border-bottom: 1px solid var(--border)`. Action kolonu sağa yaslıdır. |
| **Site Bilgi Şeridi** | Site sayfalarının en üstünde, zemin üzerinde 4 sütun: **Domain** (harici link ↗), **Site User** (alan adından önerilen kullanıcı adı, tıklayınca kopyalanır), **Runtime** (`PHP 8.4 · Laravel`), **Live Cage Usage** (canlı cgroup RAM / CPU rozeti). |
| **Onay Modalı** | Tehlikeli işlemlerde (site/DB/kullanıcı silme, servis stop/restart, reboot) açılır. Site silmede güvenlik için sitenin **domain adı** input'a yazılmadan `Delete Site` butonu aktif olmaz. |

---

## 4. Rota Haritası ve Ekranlar — Kullanıcı ve Site Alanı (`layout-main`)

### 4.1 `/dashboard` — Zenginleştirilmiş Sunucu İzleme Ekranı (Salt Okunur)
*Bu ekranda servis durdurma veya süreç sonlandırma butonları bulunmaz; yalnızca anlık ve geçmiş sistem telemetrisi sunulur.*
1. **Genişletilmiş Sunucu Özeti Kartı:** 8 bilgi kutusu: **Operating System**, **Kernel**, **Hostname**, **Uptime**, **IPv4 / IPv6**, **CPU Model & Cores**, **Memory & Swap**, **Root Disk**.
2. **Canlı Servis Durum Şeridi:** Kurulu servislerin (`OpenResty`, `PHP-FPM`, `MariaDB`, `PostgreSQL`, `Redis`, `Varnish`, `acpalius-daemon`) salt okunur aktif/pasif durum rozetleri.
3. **Monitoring Kartı (6 Adet Canlı Grafik):**
   * Sağ üstte zaman aralığı seçici: `Last 15 Minutes`, `Last 30 Minutes`, `Last Hour`, `Last 6 Hours`, `Last 24 Hours`.
   * 2×3 ızgarada 6 grafik (veriler `acpalius-daemon` tarafından `/proc`, `/sys` ve `/sys/fs/cgroup/` üzerinden toplanır):
     1. **CPU Usage (%)** — User, System ve I/O Wait serileri
     2. **Memory & Swap Usage** — Used, Cache/Buffer, Free ve Swap
     3. **Disk Usage & Disk I/O** — Doluluk oranı + Okuma/Yazma (`MB/s`)
     4. **Network Traffic** — Ağ arayüzü RX (Gelen) ve TX (Giden) bant genişliği (`KB/s` – `MB/s`)
     5. **Load Average** — 1 dk, 5 dk ve 15 dk sistem yükü
     6. **Site Kafes Kullanımı (Cgroup v2)** — En çok RAM ve CPU tüketen sitelerin karşılaştırmalı grafiği

### 4.2 `/sites` — Siteler Listesi
* Page header: `Sites` + sağda **`+ NEW SITE`** (`btn-primary`); tıklanınca yeni site modalı açılır.
* Tablo üstünde domain/site kullanıcısı araması ile yönetici için atanmış kullanıcı, durum ve uygulama filtreleri bulunur. Filtreler birbiriyle birlikte çalışır.
* Tablo kolonları: **DOMAIN** (link → `/sites/{id}`) · **ASSIGNED USER** · **SITE USER** (sitenin Linux hesabı) · **FRAMEWORK / PHP** · **RAM / CPU / DISK / MONTHLY TRANSFER** · **STATUS** · **ACTION** (`Manage`).
* Tablo altında filtrelenmiş sonuç sayısı, sayfa başına satır seçimi (10/25/50/100) ve sayfalama bulunur.
* *Rol Kuralı:* `Site Manager` rolündeki kullanıcı yalnızca kendisine atanan siteleri görür; diğer sitelere URL veya API ile erişmeye çalışırsa `403 Forbidden` döner. Site eklediğinde yeni site kendi hesabına atanır.

### 4.3 `/sites` — Yeni Site Modalı
* `New site` düğmesi site oluşturma modalını açar:
  * **PHP Application** (`Generic`, `Laravel`, `Symfony`) — PHP sürümü (`8.3` / `8.4+`), domain, alan adından otomatik önerilen site kullanıcısı, başlangıç RAM/CPU/disk ve aylık aktarım limitleri; opsiyonel Cloudflare DNS A kaydı seçeneği.
  * Site kullanıcısı alan adına göre otomatik önerilir. Admin, yeni siteyi mevcut bir Site Manager hesabına isteğe bağlı atayabilir; boş seçimde site yalnızca yöneticilerce görünür. Site Manager oluştururken yeni site otomatik olarak oluşturan hesaba atanır.
  * **Static HTML** (PHP-FPM servisi açılmaz) ve **Reverse Proxy** (`http://127.0.0.1:<port>`).
  * *Reverse Proxy güvenlik kuralı:* hedef port panelin portu veya sunucunun kendi servislerinden biri (ör. `3306`, `5432`) olamaz; aksi halde bir site paneli ya da veritabanını internete açar. Denetimi web yapar, daemon tekrarlar.
* *Varsayılan Webroot Kuralı:* Yeni açılan `Generic` ve `Static` sitelerde webroot proje dizininin kendisidir (`htdocs/<domain>/`) ve içine ACpalius karşılama `index.php` dosyası konur. `Laravel` ve `Symfony` için varsayılan webroot **`public`** (`htdocs/<domain>/public`) olur.

### 4.4 `/sites/{id}/...` — Siteye Özel Yönetim Alanı (Panelin Kalbi)
Yerleşim: **Site Bilgi Şeridi** → **Yatay Sekme Çubuğu** → **Kartlar**. (`/sites/{id}` doğrudan `/sites/{id}/settings` adresine yönlenir.)

| Sekme | URL | İçerik ve İşlev |
|---|---|---|
| **Settings** | `/sites/{id}/settings` | 1. **Domain Settings:** Domain (salt okunur) · Root Directory (proje dizinine göre; boş bırakılırsa proje dizini, ör. `public`).<br>2. **Site User & SFTP Settings:** Site kullanıcısı, SFTP host/port bilgisi ve SSH Public Keys yönetimi.<br>3. **PHP Settings:** PHP Version* (`8.3` / `8.4+`), `memory_limit`, `max_execution_time`, `max_input_time`, `max_input_vars`, `post_max_size`, `upload_max_filesize` ve `Additional Configuration Directives` (`open_basedir` gibi güvenlik direktifleri kilitlidir).<br>4. **Resource Limits** (yalnızca Admin): cgroup RAM/CPU, Linux disk kotası ve aylık HTTP aktarımı. Aylık sınır aşılınca site sonraki aya kadar 509 yanıtlar.<br>5. **Delete Site:** Domain onay modalı ile kalıcı silme. |
| **Vhost** | `/sites/{id}/vhost` | Tam genişlikte **CodeMirror 5** editörü (`600px` yükseklik) + "Varsayılana Döndür" butonu. Kaydetmeden önce allowlist güvenlik denetimi (`..` path traversal yasağı) ve `openresty -t` doğrulaması yapılır. *(Yalnızca `Admin` düzenleyebilir.)* |
| **Databases** | `/sites/{id}/databases` | Sitenin izole MariaDB ve PostgreSQL veritabanları + kullanıcıları. Yeni veritabanı/kullanıcı oluşturma, tek seferlik parola gösterimi, silme. |
| **Cache** | `/sites/{id}/cache` | 1. **Site Isolated Redis:** Aç/Kapat anahtarı, Unix soket yolu, `maxmemory` sınırı, kalıcılık (`appendonly`) seçeneği ve **Flush Cache** butonu.<br>2. **Varnish Cache (kuruluysa):** Site bazlı Aç/Kapat anahtarı, önbellek süresi, hariç tutulan URL kuralları ve **Purge Cache** butonu.<br>3. **OpenResty Optimization:** Brotli/Gzip sıkıştırma, HTTP/3 ve statik dosya cache başlıkları. |
| **SSL/TLS** | `/sites/{id}/ssl` | Aktif sertifika durumu, **Let's Encrypt / ACME DNS-01** (Cloudflare API üzerinden otomatik sertifika alma/yenileme), özel sertifika yükleme (Import Key/Cert) ve HTTPS zorlama (`Force HTTPS`). |
| **Security** | `/sites/{id}/security` | 1. **HTTP Basic Authentication:** Switch'li başlık; staging/geliştirme sitelerini kullanıcı adı + parola ile koruma (`auth_basic`).<br>2. **IP Access Control:** Siteye özel IP izin/engelleme listesi.<br>3. **OpenResty Rate Limit & WAF:** İstek hız sınırı (`limit_req`) ve hassas dosya koruma durumu. |
| **SSH/FTP** | `/sites/{id}/ssh` | Site kafesine kilitli (`ChrootDirectory`) SFTP bağlantı bilgileri ve SSH Public Key ekleme/silme listesi. |
| **File Manager** | `/sites/{id}/files` | Sol `%25` klasör ağacı + sağ `%75` dosya tablosu (`Name`, `Owner`, `Permissions`, `Size`, `Date`). CodeMirror 5 ile dosya düzenleme, yeni dosya/klasör, yeniden adlandırma, `chmod`, sürükle-bırak yükleme, indirme, `.zip` ve `.tar.gz` sıkıştırma/açma. Tüm işlemler daemon içinde site kullanıcısının yetkisine düşerek yürütülür. |
| **Cron Jobs** | `/sites/{id}/cron` | Site kullanıcısına ait zamanlanmış görevler (`Every minute`, `Hourly`, `Daily`, `Custom` şablonları + insan dili önizlemesi). |
| **Logs** | `/sites/{id}/logs` | OpenResty `access.log`, `error.log` ve PHP-FPM yavaş/hata loglarını görüntüleme, satır sayısı seçimi, arama filtresi ve canlı takip (Live Tail). |

---

## 5. Admin Area (`layout-admin` — `/admin/...`)

Sağ üstteki **`Admin Area`** butonundan erişilir. Sol menü sırası: **`‹ Back to Sites`** · **Instance** · **Database Engines** · **Users** · **Events** · **Backups** · **Security** · **Settings**.

| Menü / Rota | İçerik ve Gerçek Sistem İşlemleri |
|---|---|
| **Instance**<br>`/admin/instance` | Sağ üstte onay modalılı **`Reboot Server`** butonu. İki bölüm:<br>1. **System Services:** Kurulu servislerin (`openresty`, `php8.3-fpm` / `php8.4-fpm`, `mariadb`, `postgresql`, `redis`, `varnish`, `acpalius-daemon`) durumu, PID, RAM ve **`Start` / `Stop` / `Restart` / `Reload`** butonları (`DaemonRequest::ControlService`).<br>2. **Running Processes:** `/proc` üzerinden okunan aktif süreçler (`PID`, `Kullanıcı / Site Kafesi`, `Komut`, `CPU %`, `RAM MB`, `Durum`), `Tümü / Site Kafesleri / Sistem` filtresi ve `acpalius-*` kritik süreçler hariç **`Terminate (SIGTERM)`** aksiyonu. |
| **Instance → Service Settings**<br>`/admin/instance/settings/<servis>` | Instance sayfasının iki sekmesi vardır: **Overview** (yukarıdaki iki bölüm) ve **Service Settings**. Service Settings içinde her servisin temel ayarları kendi sayfasındadır. Ayarlar ham config dosyası olarak düzenlenmez; doğrulanan alanlar ve tipli IPC istekleri kullanılır. Şimdilik **PHP** (`…/settings/php`), **MariaDB** (`…/settings/mariadb`, yalnızca kuruluysa menüde görünür) ve **OpenResty** (`…/settings/openresty`) vardır**PostgreSQL** (`…/settings/postgresql`, yalnızca kuruluysa görünür); **Redis** (`…/settings/redis`, yalnızca kuruluysa görünür).<br>**PHP:** Her kurulu PHP sürümü için ayrı ayarlar. Paket tarafından sağlanan `php.ini` değiştirilmez; özel yönergeler ACpalius override dosyasına yazılır, `php-fpm -t` ile sınanır ve yalnızca o sürümün etkin site FPM servisleri yeniden başlatılır. Özel ayar tek işlemle kaldırılarak paket varsayılanlarına dönülebilir.<br>**MariaDB:** En fazla bağlantı, InnoDB arabellek havuzu (MB), en büyük paket (MB), yavaş sorgu günlüğü ve eşiği (sn). Boş bırakılan sayı performans profilinin değerini korur. Değerler profil dosyasıyla aynı dosyaya (`99-acpalius.cnf`) yazılır, `mariadbd --defaults-file … --help --verbose` ile sınanır, MariaDB yeniden başlatılır; açılmazsa eski dosya geri gelir.<br>**PostgreSQL:** En fazla bağlantı, shared_buffers (MB), sıralama başına bellek (MB), yavaş sorgu eşiği (ms; boşsa kayıt yok). Değerler her kümenin `conf.d/99-acpalius.conf` dosyasına yazılır, sunucu ile `-C shared_buffers` üzerinden sınanır, küme yeniden başlatılır; açılmazsa eski dosya geri gelir.<br>**Redis:** Redis'i olan her siteye uygulanan ortak ayarlar: bellek dolunca politika (varsayılan `volatile-lru`; `allkeys-*` kuyruktaki işleri de silebilir, `noeviction` yazmayı reddeder), boşta kalan istemci zaman aşımı, en fazla istemci. Bellek sınırı sitenin kendi ayarıdır. Kaydetmek ilgili tüm sitelerin Redis'ini yeniden başlatır (önbellekler boşalır); biri açılmazsa o site ve öncekiler eski ayara döner.<br>**İnce ayarlar:** Her servis sayfasının altında (MariaDB, PostgreSQL, Redis, OpenResty) gruplu kartlarda tipli alanlar; PHP sayfasında Genel/OPcache/Oturum kartları. Boş alan servis varsayılanıdır; alan tablosu dışında bir şey kabul edilmez.<br>**OpenResty:** Varsayılan yükleme sınırı (MB), gzip, keep-alive zaman aşımı, işçi başına bağlantı. Ana yapılandırma geçici kopyayla `openresty -t -c` ile sınanır, sonra reload edilir. ZIP ve ionCube gibi yalnızca sunucuda kurulu modüller açılıp kapatılabilir; modül dosyası yükleme arayüzü yoktur. |
| **Database Engines**<br>`/admin/databases` | *Kiracı sitelerin veritabanları burada kesinlikle gösterilmez.*<br>Yalnızca kurulu veritabanı motorları (**MariaDB** / **PostgreSQL**), servis durumu, aktif bağlantı sayısı ve donanıma göre otomatik hesaplanan sunucu performans profilleri (**`low_ram`**, **`balanced`**, **`high_traffic`**) yönetilir (`DaemonRequest::ApplyDbProfile`). |
| **Users**<br>`/admin/users` | Panel kullanıcıları listesi (`USER NAME`, `SITES / LIMIT`, `ROLE`, `STATUS`) ve ekleme/düzenleme formu. Roller: **`Admin`** (tam yetki, site sayısı sınırsız) ve **`Site Manager`** (yalnızca seçili sitelere erişim; Admin Area'ya giremez). Site Manager için ekleme/düzenlemede atanabilecek azami site sayısı belirlenir ve atama işlemi bu sınırı aşamaz. |
| **Events**<br>`/admin/events` | İki sekme: **Audit Log** (`DATE`, `USER`, `EVENT`, `IP` — girişler, servis müdahaleleri, ayar değişiklikleri) ve **Background Jobs** (`jobs` kuyruğu durumu ve hata çıktıları). |
| **Backups**<br>`/admin/backups` | **Restic → Cloudflare R2 / S3** yedekleme yapılandırması (Bucket, Endpoint, Access Key, Şifreleme Parolası, Zamanlama, Saklama Süresi) ve yedek geçmişinden tek tıkla geri yükleme (`Restore`). |
| **Security**<br>`/admin/security` | Üç sekme:<br>1. **Firewall (`nftables`):** Açık port kuralları tablosu (`SSH/SFTP`, `HTTP`, `HTTPS`, `Panel`, `Custom`), yeni port/CIDR kuralı ekleme ve silme.<br>2. **CrowdSec:** Kuruluysa servis durumu, engellenen IP kararları (`decisions`) tablosu ve tek tıkla ban kaldırma.<br>3. **Panel Auth & API Keys:** Yönetici `TOTP 2FA` kurulumu ve IP beyaz listeli REST API anahtarları. |
| **Settings**<br>`/admin/settings` | Dört kart halinde gerçek sistem ve entegrasyon ayarları:<br>1. **Server Identity (Hostname & Timezone):** Sunucu `Hostname` değiştirme (`hostnamectl set-hostname` + `/etc/hosts`) ve `Timezone` seçimi (`Europe/Istanbul`, `UTC`, vb. — `timedatectl set-timezone`).<br>2. **Panel Custom Domain & SSL:** Paneli SSH tüneli olmadan `https://panel.domain.com` üzerinden yayınlamak için domain tanımı ve otomatik Let's Encrypt SSL alma.<br>3. **Cloudflare Integration:** Cloudflare API Token kaydetme (şifreli), bağlantı testi ve varsayılan Email Routing ayarları.<br>4. **Notifications & Disk Guard:** Telegram Bot Token/Chat ID, Discord/Webhook URL'si ve disk doluluk uyarı eşikleri (`%85` uyarı, `%92` koruma). |

---

## 6. Etkileşim ve Davranış Kuralları

1. **Form Gönderimi:** Başarılı işlemde sayfa üstünde yeşil flash alert (`Settings saved`), doğrulama hatasında ilgili alanın altında kırmızı hata metni gösterilir.
2. **Asenkron İşler (`jobs`):** Site oluşturma, SSL alma, servis restart ve yedekleme gibi işlemler buton üzerinde yükleniyor durumu gösterir ve tamamlandığında sonucu bildirir.
3. **Tehlikeli İşlemler:** Silme, servis durdurma/yeniden başlatma ve sunucu reboot işlemleri mutlaka onay modalından geçer.
4. **Panoya Kopyalama:** Site kullanıcısı, soket yolu, IP adresi ve API anahtarları tek tıkla kopyalanır (`Copied!` bildirimi).
5. **Erişilebilirlik & Mobil Uyum:** Klavye navigasyonu için `:focus-visible` outline korunur; `992px` altında menü ve admin sidebar mobil çekmeceye (off-canvas) dönüşür, 2 kolonlu formlar tek kolona iner.

---

## 7. Adım Planı ve Kabul Kriterleri

**Her adım tamamlandığında DUR, kabul kriterlerini tek tek `✓ / ✗ + neden` şeklinde raporla ve sonraki adım için onay bekle.**

### Adım 1 — Design Token'ları ve 3 Katmanlı Kabuk (`tokens.css`, `layout-main`, `layout-admin`)
* `tokens.css` (ACpalius marka kırmızısı `#c70e2d`), `base.css`, `layout.css` dosyalarını oluşturup `rust-embed` ile göm.
* Askama tabanlı `layout-main` (75px header, `assets/logo.png`, `Dashboard` / `Sites`, sağda `Admin Area` ve kullanıcı menüsü, sabit footer) ve `layout-admin` (sunucu bilgi şeridi, 235px sidebar, `‹ Back to Sites`) şablonlarını kur.
* **Kabul Kriterleri:**
  * `✓` Header tam `75px`, logo hücresi `235px` ve sağında dikey ayraç var.
  * `✓` Container `1200px` ve ortalı; footer sabit ve sayfa içeriğini örtmüyor.
  * `✓` Admin sidebar `235px` ve aktif menü öğesinde `3px` `--primary` sol çizgi var.
  * `✓` Bileşen CSS'lerinde `tokens.css` dışında sabit hex kodu yok.

### Adım 2 — Standart Bileşen Kütüphanesi
* Bölüm 3'teki kart, sekme çubuğu, tablo, form alanı, parola üretici, durum rozeti, site bilgi şeridi ve onay modalı makrolarını Askama şablonları olarak yaz ve mevcut sayfaları bu bileşenlere geçir.
* **Kabul Kriterleri:**
  * `✓` Her kart kendi bağımsız `<form>` ve CSRF token'ına sahip.
  * `✓` Input yüksekliği `40px`, aktif sekme alt çizgisi `3px` `--primary`.
  * `✓` Site silme modalında domain yazılmadan silme butonu pasif.

### Adım 3 — Zengin Dashboard (6 Grafik) ve Sites Listesi
* `acpalius-daemon` içinde `/proc`, `/sys` ve `/sys/fs/cgroup/` örnekleyicisini kur; Dashboard'da Sistem Özeti, Servis Durum Şeridi ve **6 canlı grafiği** (CPU, Memory/Swap, Disk & Disk I/O, **Network RX/TX**, Load Average, **Site Cgroup v2**) gerçek verilerle çiz.
* `/sites` ekranını arama/filtreleme ve rol bazlı erişim kontrolüyle bağla.

### Adım 4 — Admin Area Backend & UI (`Instance`, `Database Engines`, `Users`, `Events`, `Settings`)
* `DaemonRequest` protokolüne gerçek sistem komutlarını ekle:
  * `ControlService` (`Start / Stop / Restart / Reload`) ve `SignalProcess` (`SIGTERM`) → `/admin/instance`
  * `ApplyDbProfile` (`low_ram`, `balanced`, `high_traffic`) → `/admin/databases` (kiracı DB'leri gizli)
  * `Admin` ve `Site Manager` (site atamalı) rol yetkilendirmesi → `/admin/users`
  * Audit Log kaydı → `/admin/events`
  * `SetHostname` (`hostnamectl`) ve `SetTimezone` (`timedatectl`) → `/admin/settings`

### Adım 5 — Site Area İyileştirmeleri (`htdocs`, `Varnish`, `Basic Auth` & `File Manager`)
* Yeni `Generic` ve `Static` sitelerde webroot proje dizini (`htdocs/<domain>/`) olsun.
* Site `Cache` sekmesine Redis'in yanına **Varnish Cache** kartını ekle.
* Site `Security` sekmesine **HTTP Basic Auth** ve **IP Erişim Kontrolü** kartlarını ekle.
* Mevcut `Vhost` ve `File Manager` ekranlarını yeni sekme ve bileşen yapısına oturt.

### Adım 6 — Cloudflare Entegrasyonu, DNS-01 SSL ve Panel Custom Domain SSL
* Cloudflare API token doğrulama, tek tıkla DNS A/AAAA kaydı, ACME DNS-01 otomatik SSL sertifikası, Cloudflare Email Routing ve `Admin Area -> Settings` üzerinden Panel Hostname SSL kurulumu.

### Adım 7 — PaaS (Zero-Downtime Git Deploy, Queue/Scheduler, Cron, Logs), Güvenlik (`nftables` + CrowdSec) ve Yedekleme (`Restic`)
* Kalan site sekmelerinin (`Cron Jobs`, `Logs`, Laravel/Symfony Git deploy + `systemd` işçiler) ve `Admin Area` (`Firewall`, `CrowdSec`, `Backups`) ekranlarının tamamlanması.

---

## 8. Yapma Listesi
* Kapsam dışı: Node.js ve Python uygulama tipleri, PageSpeed, ProFTPD ve parola girişli FTP/SFTP, Hetzner Cloud entegrasyonu. Site tipleri yalnızca Generic PHP, Laravel, Symfony, Static ve Reverse Proxy'dir.
* Tek sayfalık dev SPA yazma; her sekme ayrı URL'dir.
* Sekme içeriklerini tek dev forma koyma; her kart kendi `<form>` etiketine sahiptir.
* Dashboard'a servis durdurma veya süreç öldürme butonu koyma (bunlar yalnızca `Admin Area -> Instance` içindedir).
* `Admin Area -> Database Engines` sayfasında kiracı sitelerin veritabanlarını listeleme.
* Harici CDN, Node.js veya ticari lisanslı kütüphane ekleme.