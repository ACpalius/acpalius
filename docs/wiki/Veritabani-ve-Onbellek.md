# Veritabanları ve önbellek

## Veritabanı oluşturma
**Veritabanları** sekmesi → motor (MariaDB / PostgreSQL), ad, kullanıcı (boşsa adla aynı), parola (boşsa üretilir). Parola **yalnızca o anda** gösterilir. Her veritabanı kullanıcısı yalnızca kendi veritabanına erişir. Sunucu adresi `localhost`.

Silmek için veritabanı adını yazarsınız.

## Veritabanı kullanıcıları
Sekme kullanıcı bazında yönetilir. **Kullanıcı ekle** ile bir veritabanına ek kullanıcı açın (yalnızca MariaDB); her birinin kendi parolası ve yetkisi vardır: **Okuma ve yazma** ya da **salt okunur**. **Kullanıcı adına tıklayarak** parolayı ve yetkiyi değiştirin (parola boş bırakılırsa değişmez). Parolayı değiştirince uygulamanızın ayarını güncelleyin.

Site kopyalanırken ek kullanıcılar kopyaya gelmez.

## Veritabanı yöneticisi
**Yönetim Alanı → Veritabanları**'ndan Adminer ya da phpMyAdmin seçilip açılır. Sitede **"Veritabanı yöneticisini aç"** parola ya da başka bir soru sormadan yalnızca o veritabanına girer. Yalnızca HTTPS üzerinden (8871) ve panele giriş yapmış yöneticilere açıktır; panelin alan adı yoksa panelin kendi sertifikasını kullanır. 30 dakika hiç ziyaret edilmezse kendiliğinden kapanır; sitedeki düğme aynı araçla yeniden açar. Elle kapatıldıysa yöneticinin o düğmeye basması yeniden açar.

## Redis
**Önbellek** sekmesi → "Bu site için Redis çalıştır". Siteye özel, TCP portu olmayan iki soket açılır:

| Soket | Kullanım |
|---|---|
| `/run/acpalius-redis/<kullanıcı>/redis.sock` | Önbellek; bellek dolunca eski kayıtlar silinir |
| `/run/acpalius-sessions/<kullanıcı>/redis.sock` | Oturumlar; kayıt silinmez, dakikada bir diske yazılır |

Parola gerekmez: sokete yalnızca sitenin kullanıcısı erişebilir. **Önbelleği temizle** tüm anahtarları siler.

PHP oturumlarını Redis'te tutmak için uygulama ayarına oturum soketini yazın.

## Memcached
PHP sitelerinde 64 MB ile varsayılan olarak açıktır. Siteye özel tek bir soket vardır: `/run/acpalius-memcached/<kullanıcı>/memcached.sock`. TCP portu ve parola yoktur. Belleği değiştirmek veya kapatmak için **Önbellek** sekmesini kullanın.

Hesabında bellek tavanı olan sitelerde kendiliğinden açılmaz; tavan istemeden harcanmaz. `--without-redis` ile kurulan sunucuda Memcached yoktur.

Uygulamanız, soket yolunu ayarlarına yazana kadar Memcached'i kullanmaz.

## CPalius CMF
| Ayar | Değer |
|---|---|
| Redis sunucusu | `/run/acpalius-redis/<kullanıcı>/redis.sock`, port `6379` (sokette dikkate alınmaz) |
| Memcached sunucusu | `/run/acpalius-memcached/<kullanıcı>/memcached.sock` |
| Varnish adresi | `http://127.0.0.1:6081/` (yalnızca durum denetimine yanıt verir) |

PageSpeed (`ngx_pagespeed`) yoktur; o seçeneği kapalı bırakın.

## Sayfa önbelleği
Açınca hazır sayfalar web sunucusunda kısa süre saklanır; siteniz çok daha hızlı yanıt verir. Sorgu parametreli istekler, oturum/sepet çerezli ziyaretçiler ve yönetim yolları önbelleğe alınmaz. İçerik değiştirince **Önbelleği temizle**. Yanıttaki `X-Cache: HIT` başlığı çalıştığını gösterir.

## Statik HTML önbellek
Ziyaretçisi oturum açmayan siteler içindir (firma ve tanıtım siteleri). Yalnızca PHP siteleri; düz statik dosyalar zaten diskten sunulur. **Önbellek** sekmesi → **Statik HTML**.

- Sayfa bir kez üretilir, sonra belirlediğiniz gün boyunca (en çok 365) PHP çalışmadan sunulur.
- Canlı kalması gereken yolları (iletişim formu, arama) **hariç tutulacak yollara** her satıra bir tane yazın.
- Oturum, giriş ya da sepet çerezli ziyaretçiler, POST istekleri, yönetim yolları ve sorgu parametreli adresler önbelleğe alınmaz. İzleme parametreleri (`utm_*`, `fbclid`, `gclid`) yok sayılır.
- Uygulamanın kendi `Cache-Control` başlığı dikkate alınmaz, önbelleğe alınan sayfalardan `Set-Cookie` çıkarılır.
- İçerik değiştirince **Önbelleği temizle**, ardından **Önbelleği ısıt**: sunucu `sitemap.xml` okuyup en çok 2000 sayfayı gezer, ilk ziyaretçi hazır sayfa alır. Yalnızca Cloudflare adreslerine açık sitede ısıtma çalışmaz.

## Varnish
Kuruluysa site bazında açılır; Varnish yalnızca en az bir site kullanırken çalışır; önbelleğe alınmayacak yolları her satıra bir tane yazın.
