---

## 0. Rol, Hedef ve Kesin Kurallar

Sen bu projede **ACpalius** sunucu kontrol panelinin arayüz ve uçtan uca entegrasyon geliştiricisisin.
**Hedef:** OpenResty, PHP-FPM (8.3 / 8.4+), MariaDB, PostgreSQL ve site bazlı izole Redis üzerine kurulu ACpalius için; ana projemiz **CPalius**'un "Enterprise Flat Design (Golden Ratio 1.618)" tasarım sistemiyle kardeş ürün olan (koyu lacivert iskelet, keskin flat çizgiler, ACpalius Kırmızısı `#C70E2D` marka imzası), **3 katmanlı tam izolasyona** sahip yönetim arayüzünü mevcut Rust backend (`acpalius-core`, `acpalius-daemon`, `acpalius-web`) üzerine kurmak.

### Kesin Kurallar
1. **Marka ve Lisans Özgünlüğü:** Başka hiçbir panelin adı, logosu, SVG ikonu veya HTML/CSS/JS kodu kopyalanmaz; görünüm bir başka panele benzetilmez. ACpalius'un kendi marka kimliği (`assets/logo.png`, `assets/ikon.png`, kırmızı logo aynen korunur) ve yalnızca kullanılan, MIT lisanslı minimal satır içi SVG ikonlar kullanılır.
2. **Teknoloji Yığını (Proje Kurallarıyla Uyum):**
   - Backend & Şablonlar: **Rust + Axum + Askama** (compile-time checked templates) + gömülü **HTMX** (kısmi sayfa güncellemeleri).
   - Varlık Gömme: Tüm CSS, JS ve ikon dosyaları **`rust-embed`** ile `acpalius-web` tek binary içine gömülür. Sunucuda Node.js, npm veya harici CDN **kullanılmaz**.
   - **Sıfır CSS framework'ü:** Tabler, Bootstrap ve benzerleri kullanılmaz, onların üzerine giydirme yapılmaz. Izgara ve bileşenler elde yazılmış saf CSS (Grid/Flexbox) ile `tokens.css`, `base.css`, `layout.css`, `components.css` dosyalarında yazılır.
   - **Etkileşim:** Modallar yerel HTML `<dialog>` (geçiş döneminde `.modal` kabuğu), menüler `<details>/<summary>` ya da `ui.js`; panoya kopyalama, parola üretme, silme onayı gibi küçük işler bağımlılıksız `ui.js` / `app.js` ile yapılır.
   - **Grafikler (uPlot):** 6 canlı zaman serisi grafiği (CPU, Memory/Swap, Disk I/O, Network RX/TX, Load Average, Site Cgroup) MIT lisanslı tek dosyalık **uPlot** (`uPlot.iife.min.js` + `uPlot.min.css`, ~45 KB) ile çizilir; dosyalar `rust-embed` ile gömülür. Seri renkleri token'lardan gelir (`--ac-brand`, `--cp-primary`, `--cp-gold`, `--cp-success`), eksen etiketleri `--cp-font-mono`, çizgiler düz ve keskindir. Kapasite/doluluk çubukları saf CSS ile çizilir. ApexCharts ve ticari kütüphaneler kullanılmaz.
   - **Editör:** Vhost ve Dosya Yöneticisi için **CodeMirror 5** (CodeMirror 6 bir paketleyici gerektirdiği için kullanılmaz); koyu temalıdır.
3. **Design Token Disiplini:** Tüm renkler, boşluklar ve yarıçaplar **CSS değişkenleri** (`tokens.css`) üzerinden gelir. `tokens.css` dışında hiçbir dosyada sabit hex ya da `rgb()/rgba()` yazılmaz (`assets.rs` testi bunu denetler).
4. **Önce Kabuk ve Bileşenler, Sonra Ekranlar:** Bir ekran, bileşen kütüphanesinde tanımlı olmayan bir stil icat edemez.
5. **Mevcut Backend Bağlantısı:** Mevcut Axum rotaları, SQLite (`state.db`) sorguları ve `DaemonRequest` IPC komutları doğrudan kullanılır; yeni tasarım yalnızca bu dokümanı, gömülü CSS/JS katmanını ve Askama şablonlarının görsel kabuğunu değiştirir. Sahte/fixture veri bırakılmaz.
6. **Çoklu Dil (`i18n`):** Tüm arayüz metinleri çeviri anahtarı ile yazılır (**Türkçe `tr`** ve **İngilizce `en`**).
7. **Güvenlik Kırmızı Çizgileri (Proje Kuralları):**
   - `acpalius-web` asla `root` çalışmaz; sistem işlemlerini yalnızca `acpalius-daemon` tipli IPC istekleriyle yapar. Tipli istek kuralı ve onaylı istisnaları proje kurallarındadır ve bu dokümandan önce gelir.
   - Asla `sh -c` veya `bash -c` kullanılmaz.
   - Site kullanıcılarının shell'i `/usr/sbin/nologin` olur; yalnızca SSH Public Key ile Chroot SFTP kullanılır (SFTP'de parola girişi ve ProFTPD yasaktır). Ayrıca TLS zorunlu Pure-FTPd sanal FTP hesapları desteklenir.
   - Tüm siteler `/home/<site_user>/` kafesinde yaşar; proje `htdocs/<domain>/` altındadır. Varsayılan webroot proje dizininin kendisi (Laravel ve Symfony için `public`) olur.
8. **Altyapı ve Yollar (Proje Kuralları):**
   - Web sunucusu yalnızca **OpenResty**'dir (Nginx paketi kurulmaz).
   - PHP-FPM'e yalnızca **Unix soketi** ile bağlanılır, TCP port kullanılmaz; her sitenin kendi FPM servisi ve soketi vardır.
   - `/home/<site_user>` root sahipliğinde (`0755`) SFTP chroot'udur; altında `htdocs/<domain>/`, `tmp/`, `logs/` bulunur.
9. **Tema:** Tek tema vardır: koyu lacivert iskelet (navbar, sidebar, footer) üzerinde açık gri çalışma zemini.
10. **Yazı tipleri:** `Roboto`, `Roboto Condensed` ve `JetBrains Mono` adlarla istenir; yazı tipi dosyası gömülmedikçe sistem yazı tiplerine (`Segoe UI`, `Arial`, `Arial Narrow`, `ui-monospace`) düşer. Harici font yüklenmez.

---

## 1. Global Sayfa Kabuğu ve 3 Katmanlı İzolasyon

ACpalius arayüzü birbirine karışmayan **3 ayrı alandan** oluşur:
1. **Kullanıcı Alanı (`layout-main` — `/`, `/sites`):** Sunucu izleme (`Dashboard`) ve site listesi (`Sites`).
2. **Site Alanı (`layout-main` + Site Kabuğu — `/sites/{id}/...`):** Bir siteye tıklandığında açılan, diğer sitelerden tamamen yalıtılmış yönetim ekranı.
3. **Yönetim Alanı (`layout-admin` — `/admin/...`):** Yalnızca `Admin` rolünün erişebildiği, sol menülü sistem ve sunucu yönetim konsolu.

### 1.1 `layout-main` — Kullanıcı ve Site Alanı

```
┌──────────────┬───────────────────────────────────────────────┬──────────────┬──────┬────────┐
│ LOGO (235)   │  DASHBOARD   SITES                             │ ADMIN AREA   │ TR|EN│ (●) ▾  │  ← navbar 64px, --cp-darker
│ beyaz blok   │  (aktif: altta 3px --ac-brand)                 │ (yalnız Admin)│      │        │
├──────────────┴───────────────────────────────────────────────┴──────────────┴──────┴────────┤
│                                                                                              │
│                 ┌──────────── container max-width 1200px, ortalı ────────────┐               │  ← zemin --cp-light
│                 │  sayfa içeriği                                              │               │
│                 └─────────────────────────────────────────────────────────────┘               │
├──────────────────────────────────────────────────────────────────────────────────────────────┤
│ 3px --ac-brand şerit │ [Dil ▾]   Docs | GitHub | MIT | © 2026 ACpalius   v<sürüm>              │  ← footer --cp-darkest
└──────────────────────────────────────────────────────────────────────────────────────────────┘
```

* **Navbar (`<header class="app-header">`, yükseklik `--navbar-h` = `64px`):** Zemin `--cp-darker`, alt kenarlık `1px solid` (`--ac-line-on-dark`).
  * **Logo bloğu:** Genişlik `--sidebar-w` (`235px`, Admin sidebar'ıyla birebir hizalı), zemin saf `--cp-white`, `border-right: 1px solid var(--cp-border-light)` ve alt kenarda `3px solid var(--ac-brand)` marka çizgisi. İçinde `assets/logo.png` yüksek kontrastla görünür.
  * **Ana linkler:** Büyük harfli Roboto Condensed (`DASHBOARD`, `SITES`), `--cp-steel-light`; hover/aktif durumda `--cp-white` ve altta `3px solid var(--ac-brand)`.
  * **Sağ blok:** `ADMIN AREA` (yalnızca `Admin` rolü), TR/EN dil seçici, kullanıcı menüsü (`<details>`; **Account Settings**, **2FA Security**, **Logout**).
* **Footer:** Zemin `--cp-darkest`, üstte `3px solid var(--ac-brand)` şerit. Dil `<select>`, `Docs | GitHub | MIT License | © 2026 ACpalius` ve sürüm. İçeriğin footer altında kalmaması için sayfa sonunda boşluk bırakılır.
* **Container:** `max-width: var(--container-max)` (`1200px`), ortalı, `padding: 0 16px`.

### 1.2 `layout-admin` — Admin Area (Sistem Yönetim Konsolu)

```
┌──────────────┬────────────────────────────────────────────────────────┬─────┬─────┬────────┐
│ LOGO (235)   │  IPv4 · OS · Hostname · TZ · CPU · RAM (mono, steel)   │ 🔔  │ TR  │ (●) ▾  │  ← navbar 64px
│ beyaz blok   │                                                         │     │     │        │
├──────────────┼────────────────────────────────────────────────────────┴─────┴─────┴────────┤
│ ‹ BACK TO    │  Sayfa Başlığı (h1, Roboto Condensed)          [Sağ üst aksiyon butonu]     │
│   DASHBOARD  │  ┌ kart ───────────────────────────────────────────────────────────┐        │
│ ──────────── │  │                                                                  │        │
│ INSTANCE     │  └──────────────────────────────────────────────────────────────────┘        │
│ DATABASES    │                                                                              │
│ USERS …      │                                                                              │
└──────────────┴──────────────────────────────────────────────────────────────────────────────┘
```

* **Sunucu özeti:** Navbar'ın koyu lacivert kısmında `IPv4 · OS · Hostname · Timezone · CPU · RAM` `--cp-steel-light` monospace metinle gösterilir. Sağ blokta bildirim zili (okunmamış sayısı ve aktif iş sayacı), dil seçici ve kullanıcı menüsü bulunur.
* **Sol Menü:** Genişlik `235px`, zemin `--cp-dark`, tam yükseklik. En üstte **`‹ BACK TO DASHBOARD`**. Menü: **Instance** · **Database Engines** · **Users** · **Events** · **Backups** · **Security** · **Settings**. Aktif öğe: `border-left: 3px solid var(--ac-brand)` ve hafif aydınlatılmış zemin (`--ac-hover-on-dark`).
* **İçerik:** Sidebar'ın sağında akışkan genişlik, zemin `--cp-light`.
* **Mobil (`< 992px`):** Menü ve sidebar çekmeceye dönüşür; 2 kolonlu formlar tek kolona iner.

---

## 2. Design Token'ları (`tokens.css`)

Tek renk ve ölçü kaynağı; başka hiçbir dosya renk yazmaz.

```css
:root {
  /* ACpalius Marka İmzası (Sinyal & Aktif Odak) */
  --ac-brand: #C70E2D;  --ac-brand-hover: #A80B25;  --ac-brand-soft: rgba(199, 14, 45, 0.08);

  /* CPalius Enterprise Flat İskelet & Çelik Tonları */
  --cp-primary: #3A6A87; --cp-primary-dark: #2C5570; --cp-primary-light: #4A7C9B;
  --cp-gold: #C8A86E;    --cp-gold-hover: #B89858;

  /* Yüzeyler */
  --cp-dark: #1A2A3A; --cp-darker: #0D1B2A; --cp-darkest: #081420; --cp-code-bg: #0A1628;
  --cp-light: #F0F2F5; --cp-lighter: #F7F8FA; --cp-white: #FFFFFF;

  /* Kenarlık & Metin */
  --cp-border: #D0D5DD; --cp-border-light: #E4E7EC;
  --cp-text: #2C3E50; --cp-text-secondary: #5A6B7D; --cp-text-muted: #5F6F80;
  --cp-steel: #8B9DAF; --cp-steel-light: #A8B5C4;

  /* Durum Renkleri */
  --cp-success: #27AE60; --cp-danger: #B91C1C; --cp-danger-hover: #991B1B; --cp-warn: #D97706;

  /* Tipografi */
  --cp-font-body: 'Roboto', 'Segoe UI', Arial, sans-serif;
  --cp-font-heading: 'Roboto Condensed', 'Arial Narrow', Arial, sans-serif;
  --cp-font-mono: 'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  --fs-xs: 11px; --fs-sm: 13px; --fs-base: 15px; --fs-md: 17px; --fs-lg: 20px; --fs-xl: 26px;

  /* Ölçüler & Keskin Geometri */
  --navbar-h: 64px; --sidebar-w: 235px; --container-max: 1200px; --radius: 2px; --tr-fast: 0.15s ease;
}
```

**Türetilmiş token'lar** (yalnızca `tokens.css` içinde, koyu zemindeki saydam çizgiler ve grafik serileri için; yukarıdaki renklerden başka renk eklemez): `--ac-line-on-dark` (`rgba(255,255,255,0.08)`), `--ac-hover-on-dark` (`rgba(255,255,255,0.06)`), `--ac-backdrop` (modal perdesi) ve grafik serileri `--series-1…8` (`--ac-brand`, `--cp-primary`, `--cp-gold`, `--cp-success` ve açık tonları).

**Geometri:** Kart, buton, input, tablo ve rozetlerde köşe yarıçapı en çok `3px` (varsayılan `--radius` = `2px`); yumuşak şişkin gölge, gradyan, pastel hap rozet ve dekoratif ikon kutusu yoktur.

---

## 3. Bileşen Kütüphanesi

Tüm ekranlarda yalnızca aşağıdaki standart bileşenler kullanılır:

| Bileşen | Spesifikasyon |
|---|---|
| **Zemin** | Çalışma zemini `--cp-light`; metin `--cp-text`; ikincil metin `--cp-text-secondary`; yardım metni `--cp-text-muted`. |
| **Page Header** | `display: flex; justify-content: space-between; align-items: center`. Solda `h1` (Roboto Condensed, büyük harf, `--fs-xl`), sağda opsiyonel aksiyon butonu (ör. `+ ADD SITE`). |
| **Card** | `background: var(--cp-white); border: 1px solid var(--cp-border-light); border-top: 3px solid var(--cp-dark)`. Ana özet/vurgu kartında üst çizgi `--ac-brand`, etkileşimli kartta hover'da `--cp-gold`. Gölge yoktur. Kart içine ikinci kart konmaz (File Manager çift paneli hariç). |
| **Card Header** | Roboto Condensed, `--fs-md`, `border-bottom: 1px solid var(--cp-border-light)`. Varyantlar: (a) düz başlık; (b) başlık + alt meta satırı (ör. `Socket: /run/acpalius-redis/site_1.sock`); (c) switch'li başlık + sağda ikincil aksiyon butonu. |
| **Card Form** | İç boşluk `22px 24px`. **Kaydet butonu her kartın kendi formundadır ve sağa yaslıdır.** Her kart bağımsız `<form>` ve bağımsız CSRF token'ı taşır. |
| **Input / Select** | Yükseklik `40px`, `border: 1px solid var(--cp-border)`, `border-radius: var(--radius)`; focus'ta kenarlık `--cp-primary`. |
| **Form Help Text** | Input altında `--fs-sm`, `--cp-text-muted`. |
| **Butonlar** | Düz dikdörtgen, `border-radius: var(--radius)`, Roboto Condensed bold, büyük harf, `letter-spacing: 1.2px`, `2px solid` kenarlık. **Sayfa ana CTA** (`+ ADD SITE`): `--ac-brand` zemin, beyaz metin. **Kaydet / Uygula / Oluştur:** `--cp-dark` ya da `--cp-primary` zemin, beyaz metin (kırmızı ekranı boğmaz, silmeyle karışmaz). **İkincil / İptal:** şeffaf zemin, `1px solid var(--cp-border)`. **Tehlikeli** (DELETE, STOP, TERMINATE): şeffaf zemin, `--cp-danger` kenarlık ve metin; hover'da `--cp-danger` dolgu + beyaz metin. Boyutlar `btn-lg` / `btn-md` / `btn-sm`. |
| **Uyarı Blokları** | `border-left: 3px solid` (`--cp-success`, `--cp-danger`, `--cp-primary`, `--cp-gold`), açık zemin. |
| **Durum Etiketi** | Köşeli (`--radius`), monospace, `1px solid` çerçeveli teknik etiket (`RUNNING`, `STOPPED`, `CAGED`, `WARNING`); hap ve pastel dolgu yoktur. |
| **Sekme Çubuğu (Tab Bar)** | Beyaz zemin, keskin kenarlık, Roboto Condensed büyük harf. Her sekme gerçek bir URL bağlantısıdır. **Aktif sekme:** altta `3px solid var(--ac-brand)`. |
| **Tablo (`entity-table`)** | `thead`: `--cp-dark` zemin, `--cp-white` metin, Roboto Condensed büyük harf `12px`, `letter-spacing: 1px`, altta `3px solid var(--ac-brand)`. Satırlar zebra (`--cp-white` / `--cp-lighter`); linkler `--cp-primary-dark`. Sayısal kolonlar (PID, CPU, RAM, Port, Boyut) `--cp-font-mono` ve `font-variant-numeric: tabular-nums`. Action kolonu sağa yaslıdır. |
| **Site Bilgi Şeridi** | Site sayfalarının en üstünde koyu (`--cp-dark`) kompakt bant: **DOMAIN**, **SITE USER**, **ROOT PATH**, **IP**, **CAGE**; tıklayınca kopyalanan monospace değerler. Altında sekme çubuğu. |
| **Kod / Vhost / Log** | `--cp-code-bg` zemin, solda `3px solid var(--ac-brand)`, `--cp-font-mono` `13px`; CodeMirror 5 koyu tema. |
| **Onay Modalı** | Tehlikeli işlemlerde (site/DB/kullanıcı silme, servis stop/restart, reboot) açılır. Site silmede sitenin **domain adı** yazılmadan `Delete Site` butonu aktif olmaz. |
| **Doluluk Çubuğu** | Saf CSS; düz, keskin; renk eşikleri `--cp-success` / `--cp-warn` / `--cp-danger`. |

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
| **SSL/TLS** | `/sites/{id}/ssl` | Aktif sertifika durumu (veren, geçerlilik, parmak izi, kalan gün), kendi sertifikasını yükleme ve HTTPS yönlendirme anahtarı (Aşama 2, yapıldı); **Let's Encrypt** kartı (HTTP-01 ya da Cloudflare ile DNS-01, `www` ve joker seçenekleri, otomatik yenileme durumu; e-posta yoksa `/account` bağlantısı), Cloudflare kartı (mod, Origin CA) ve HTTPS zorlama (Aşama 2–5, yapıldı). |
| **Security** | `/sites/{id}/security` | 1. **HTTP Basic Authentication:** Switch'li başlık; staging/geliştirme sitelerini kullanıcı adı + parola ile koruma (`auth_basic`).<br>2. **IP Access Control:** Siteye özel IP izin/engelleme listesi.<br>3. **OpenResty Rate Limit & WAF:** İstek hız sınırı (`limit_req`) ve hassas dosya koruma durumu. |
| **SSH/FTP** | `/sites/{id}/ssh` | Site kafesine kilitli (`ChrootDirectory`) SFTP bağlantı bilgileri ve SSH Public Key ekleme/silme listesi. |
| **File Manager** | `/sites/{id}/files` | Sol `%25` klasör ağacı + sağ `%75` dosya tablosu (`Name`, `Owner`, `Permissions`, `Size`, `Date`). CodeMirror 5 ile dosya düzenleme, yeni dosya/klasör, yeniden adlandırma, `chmod`, sürükle-bırak yükleme, indirme, `.zip` ve `.tar.gz` sıkıştırma/açma. Tüm işlemler daemon içinde site kullanıcısının yetkisine düşerek yürütülür. Üst çubukta tıklanır yol + elle yol girme, yükleme, yeni dosya/klasör, arşivle, kopyala/kes/yapıştır, izinler, sahipliği onar, sil; süzgeç, ad ve içerik arama (50 000 öğe, 5 sn, 200 sonuç sınırlı), gizli dosya anahtarı. Satır onay kutusu + Shift aralığı + Ctrl çoklu seçim, sağ tık menüsü, F2/Del/Ctrl+A/C/X/V. Sürükle-bırak yüklemede yüzde, hız ve iptal. Arşiv penceresi (otomatik ad: tek öğe `<ad>.zip`, çoklu `<klasör>-YYYYMMDD-HHMM.zip`, biçim, hedef klasör, üzerine yazma onayı); açma penceresi (bu klasöre / arşiv adıyla yeni klasöre / özel yol, atla/üzerine yaz, açılan sayı ve boyut bildirimi). chmod penceresi: 3×3 onay kutusu + sekizlik girdi, klasörde özyinelemeli ve dosya/klasör kapsamı. Editör: koyu `--cp-code-bg`, dil kipi, katlama, Ctrl+S, Ctrl+F/Ctrl+H, satıra git, kaydırma, tam ekran, 5 MB üst sınır ve ikili dosya reddi, **Sözdizimi denetle** (PHP `php -l`, JSON/TOML/YAML/XML/INI/.env daemon'da, JS/CSS/HTML tarayıcıda); hatalı satır kırmızı arka plan + oluk işareti + üst şeritte "satıra git"; hata varsa kaydetmeden önce onay sorulur ama kayıt engellenmez. Görseller (png, jpg, gif, webp, svg) `<img>` içinde önizlenir. Silme, izin, sahiplik onarımı, arşivden çıkarma ve kaydetme Events'e (audit) yazılır. |
| **Cron Jobs** | `/sites/{id}/cron` | Site kullanıcısına ait zamanlanmış görevler (`Every minute`, `Hourly`, `Daily`, `Custom` şablonları + insan dili önizlemesi). |
| **Logs** | `/sites/{id}/logs` | OpenResty `access.log`, `error.log` ve PHP-FPM yavaş/hata loglarını görüntüleme, satır sayısı seçimi, arama filtresi ve canlı takip (Live Tail). |

---

## 5. Admin Area (`layout-admin` — `/admin/...`)

Sağ üstteki **`Admin Area`** butonundan erişilir. Sol menü sırası: **`‹ Back to Dashboard`** · **Instance** · **Database Engines** · **Users** · **Events** · **Backups** · **Security** · **Settings**.

| Menü / Rota | İçerik ve Gerçek Sistem İşlemleri |
|---|---|
| **Instance**<br>`/admin/instance` | Sağ üstte onay modalılı **`Reboot Server`** butonu. İki bölüm:<br>1. **System Services:** Kurulu servislerin (`openresty`, `php8.3-fpm` / `php8.4-fpm`, `mariadb`, `postgresql`, `redis`, `varnish`, `acpalius-daemon`) durumu, PID, RAM ve **`Start` / `Stop` / `Restart` / `Reload`** butonları (`DaemonRequest::ControlService`).<br>2. **Running Processes:** `/proc` üzerinden okunan aktif süreçler (`PID`, `Kullanıcı / Site Kafesi`, `Komut`, `CPU %`, `RAM MB`, `Durum`), `Tümü / Site Kafesleri / Sistem` filtresi ve `acpalius-*` kritik süreçler hariç **`Terminate (SIGTERM)`** aksiyonu. |
| **Instance → Service Settings**<br>`/admin/instance/settings/<servis>` | Instance sayfasının iki sekmesi vardır: **Overview** (yukarıdaki iki bölüm) ve **Service Settings**. Service Settings içinde her servisin temel ayarları kendi sayfasındadır. Ayarlar ham config dosyası olarak düzenlenmez; doğrulanan alanlar ve tipli IPC istekleri kullanılır. Şimdilik **PHP** (`…/settings/php`), **MariaDB** (`…/settings/mariadb`, yalnızca kuruluysa menüde görünür) ve **OpenResty** (`…/settings/openresty`) vardır. **PostgreSQL** (`…/settings/postgresql`, yalnızca kuruluysa görünür); **Redis** (`…/settings/redis`, yalnızca kuruluysa görünür).<br>**PHP:** Her kurulu PHP sürümü için ayrı ayarlar. Paket tarafından sağlanan `php.ini` değiştirilmez; özel yönergeler ACpalius override dosyasına yazılır, `php-fpm -t` ile sınanır ve yalnızca o sürümün etkin site FPM servisleri yeniden başlatılır. Özel ayar tek işlemle kaldırılarak paket varsayılanlarına dönülebilir.<br>**MariaDB:** En fazla bağlantı, InnoDB arabellek havuzu (MB), en büyük paket (MB), yavaş sorgu günlüğü ve eşiği (sn). Boş bırakılan sayı performans profilinin değerini korur. Değerler profil dosyasıyla aynı dosyaya (`99-acpalius.cnf`) yazılır, `mariadbd --defaults-file … --help --verbose` ile sınanır, MariaDB yeniden başlatılır; açılmazsa eski dosya geri gelir.<br>**PostgreSQL:** En fazla bağlantı, shared_buffers (MB), sıralama başına bellek (MB), yavaş sorgu eşiği (ms; boşsa kayıt yok). Değerler her kümenin `conf.d/99-acpalius.conf` dosyasına yazılır, sunucu ile `-C shared_buffers` üzerinden sınanır, küme yeniden başlatılır; açılmazsa eski dosya geri gelir.<br>**Redis:** Redis'i olan her siteye uygulanan ortak ayarlar: bellek dolunca politika (varsayılan `volatile-lru`; `allkeys-*` kuyruktaki işleri de silebilir, `noeviction` yazmayı reddeder), boşta kalan istemci zaman aşımı, en fazla istemci. Bellek sınırı sitenin kendi ayarıdır. Kaydetmek ilgili tüm sitelerin Redis'ini yeniden başlatır (önbellekler boşalır); biri açılmazsa o site ve öncekiler eski ayara döner.<br>**İnce ayarlar:** Her servis sayfasının altında (MariaDB, PostgreSQL, Redis, OpenResty) gruplu kartlarda tipli alanlar; PHP sayfasında Genel/OPcache/Oturum kartları. Boş alan servis varsayılanıdır; alan tablosu dışında bir şey kabul edilmez.<br>**OpenResty:** Varsayılan yükleme sınırı (MB), gzip, keep-alive zaman aşımı, işçi başına bağlantı. Ana yapılandırma geçici kopyayla `openresty -t -c` ile sınanır, sonra reload edilir. ZIP ve ionCube gibi yalnızca sunucuda kurulu modüller açılıp kapatılabilir; modül dosyası yükleme arayüzü yoktur. |
| **Database Engines**<br>`/admin/databases` | *Kiracı sitelerin veritabanları burada kesinlikle gösterilmez.*<br>Yalnızca kurulu veritabanı motorları (**MariaDB** / **PostgreSQL**), servis durumu, aktif bağlantı sayısı ve donanıma göre otomatik hesaplanan sunucu performans profilleri (**`low_ram`**, **`balanced`**, **`high_traffic`**) yönetilir (`DaemonRequest::ApplyDbProfile`). |
| **Users**<br>`/admin/users` | Panel kullanıcıları listesi (`USER NAME`, `SITES / LIMIT`, `ROLE`, `STATUS`) ve ekleme/düzenleme formu. Roller: **`Admin`** (tam yetki, site sayısı sınırsız) ve **`Site Manager`** (yalnızca seçili sitelere erişim; Admin Area'ya giremez). Site Manager için ekleme/düzenlemede atanabilecek azami site sayısı belirlenir ve atama işlemi bu sınırı aşamaz. |
| **Events**<br>`/admin/events` | İki sekme: **Audit Log** (`DATE`, `USER`, `EVENT`, `IP` — girişler, servis müdahaleleri, ayar değişiklikleri) ve **Background Jobs** (`jobs` kuyruğu durumu ve hata çıktıları). |
| **Backups**<br>`/admin/backups` | **Restic → Cloudflare R2 / S3** yedekleme yapılandırması (Bucket, Endpoint, Access Key, Şifreleme Parolası, Zamanlama, Saklama Süresi) ve yedek geçmişinden tek tıkla geri yükleme (`Restore`). |
| **Security**<br>`/admin/security` | Üç sekme:<br>1. **Firewall (`nftables`):** Açık port kuralları tablosu (`SSH/SFTP`, `HTTP`, `HTTPS`, `Panel`, `Custom`), yeni port/CIDR kuralı ekleme ve silme.<br>2. **CrowdSec:** Kuruluysa servis durumu, engellenen IP kararları (`decisions`) tablosu, tek tıkla ban kaldırma, elle engel formu ve ince ayar kartı (engel süresi, izlenen kaynaklar, tespit paketleri, asla engellenmeyecek ağlar).<br>3. **Panel Auth & API Keys:** Yönetici `TOTP 2FA` kurulumu ve IP beyaz listeli REST API anahtarları. |
| **Settings**<br>`/admin/settings` | Dört kart halinde gerçek sistem ve entegrasyon ayarları:<br>1. **Server Identity (Hostname & Timezone):** Sunucu `Hostname` değiştirme (`hostnamectl set-hostname` + `/etc/hosts`) ve `Timezone` seçimi (`Europe/Istanbul`, `UTC`, vb. — `timedatectl set-timezone`).<br>2. **Panel Custom Domain & SSL:** Paneli SSH tüneli olmadan `https://panel.domain.com` üzerinden yayınlamak için domain tanımı ve otomatik Let's Encrypt SSL alma.<br>3. **Cloudflare:** Sunucu geneli token yoktur; her hesap kendi token'ını `/account` sayfasındaki Cloudflare kartından bağlar (admin dahil, hesaplar birbirinin token'ını kullanamaz).<br>4. **Notifications & Disk Guard:** Telegram Bot Token/Chat ID, Discord/Webhook URL'si ve disk doluluk uyarı eşikleri (`%85` uyarı, `%92` koruma). |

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

### Adım 1 — Design Token'ları, Saf CSS ve 3 Katmanlı Kabuk (`tokens.css`, `base.css`, `layout.css`, `components.css`)
* Tabler CSS/JS projeden kaldırılır; dört saf CSS dosyası yazılır ve `rust-embed` ile gömülür.
* `layout-main` (64px koyu navbar, 235px beyaz logo bloğu, koyu footer) ve `layout-admin` (beyaz logo bloğu + 235px koyu sidebar, sunucu özeti) şablonlarının görsel kabuğu kurulur. Henüz yeni tasarıma taşınmamış sayfalar geçiş döneminde `components.css` içindeki eski sınıf adlarını (`card`, `btn`, `row`, `col-*`) saf CSS olarak kullanır; ekran ekran taşınırken yeniden adlandırılır.
* **Kabul Kriterleri:**
  * `✓` Navbar tam `64px`; logo bloğu `235px`, beyaz, sağında `1px` ayraç ve `3px` `--ac-brand` çizgi.
  * `✓` Container `1200px` ve ortalı; footer içeriği örtmüyor, üstünde `3px` `--ac-brand` şerit.
  * `✓` Admin sidebar `235px`, `--cp-dark`; aktif menü öğesinde `3px` `--ac-brand` sol çizgi.
  * `✓` `tokens.css` dışında sabit hex/rgba yok; projede Tabler/Bootstrap CSS ve JS dosyası kalmadı.

### Adım 2 — Standart Bileşen Kütüphanesi
* Bölüm 3'teki kart, sekme çubuğu, tablo, form alanı, parola üretici, durum rozeti, site bilgi şeridi ve onay modalı makrolarını Askama şablonları olarak yaz ve mevcut sayfaları bu bileşenlere geçir.
* **Kabul Kriterleri:**
  * `✓` Her kart kendi bağımsız `<form>` ve CSRF token'ına sahip.
  * `✓` Input yüksekliği `40px`, aktif sekme alt çizgisi `3px` `--cp-primary`.
  * `✓` Site silme modalında domain yazılmadan silme butonu pasif.

### Adım 3 — Zengin Dashboard (6 uPlot Grafiği) ve Sites Listesi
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
* Kapsam dışı: Node.js ve Python uygulama tipleri, PageSpeed, ProFTPD, parola girişli SFTP, Hetzner Cloud entegrasyonu. Site tipleri Generic PHP, Laravel, Symfony, CPalius, WHMCS, OpenCart, WordPress, Static ve Reverse Proxy'dir.
* Tek sayfalık dev SPA yazma; her sekme ayrı URL'dir.
* Sekme içeriklerini tek dev forma koyma; her kart kendi `<form>` etiketine sahiptir.
* Dashboard'a servis durdurma veya süreç öldürme butonu koyma (bunlar yalnızca `Admin Area -> Instance` içindedir).
* `Admin Area -> Database Engines` sayfasında kiracı sitelerin veritabanlarını listeleme.
* Harici CDN, Node.js, CSS framework'ü (Tabler, Bootstrap) veya ticari lisanslı kütüphane ekleme.
* Hap rozet, pastel dolgu, gradyan, şişkin gölge ve dekoratif ikon kutusu kullanma.