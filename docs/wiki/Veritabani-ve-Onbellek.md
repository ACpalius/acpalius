# Veritabanları ve önbellek

## Veritabanı oluşturma
**Veritabanları** sekmesi → motor (MariaDB / PostgreSQL), ad, kullanıcı (boşsa adla aynı), parola (boşsa üretilir). Parola **yalnızca o anda** gösterilir. Her veritabanının ayrı kullanıcısı vardır ve yalnızca kendi veritabanına erişir. Sunucu adresi `localhost`.

Parola unutulduysa **Yeni parola** verin ve uygulamanızın ayarını güncelleyin. Silmek için veritabanı adını yazarsınız.

## Veritabanı yöneticisi
**Yönetim Alanı → Veritabanı motorları**'ndan Adminer ya da phpMyAdmin seçilip açılır. Sitede **"Veritabanı yöneticisini aç"** parola sormadan yalnızca o veritabanına girer. Panele HTTPS'li bir alan adı verilene kadar kendi portunda düz HTTP ile çalışır ve 30 dakika hiç ziyaret edilmezse kendiliğinden kapanır.

## Redis
**Önbellek** sekmesi → "Bu site için Redis çalıştır". Siteye özel, TCP portu olmayan iki soket açılır:

| Soket | Kullanım |
|---|---|
| `/run/acpalius-redis/<kullanıcı>/redis.sock` | Önbellek; bellek dolunca eski kayıtlar silinir |
| `/run/acpalius-sessions/<kullanıcı>/redis.sock` | Oturumlar; kayıt silinmez, dakikada bir diske yazılır |

Parola gerekmez: sokete yalnızca sitenin kullanıcısı erişebilir. **Önbelleği temizle** tüm anahtarları siler.

PHP oturumlarını Redis'te tutmak için uygulama ayarına oturum soketini yazın.

## Sayfa önbelleği
Açınca hazır sayfalar web sunucusunda kısa süre saklanır; siteniz çok daha hızlı yanıt verir. Sorgu parametreli istekler, oturum/sepet çerezli ziyaretçiler ve yönetim yolları önbelleğe alınmaz. İçerik değiştirince **Önbelleği temizle**. Yanıttaki `X-Cache: HIT` başlığı çalıştığını gösterir.

## Varnish
Kuruluysa site bazında açılır; önbelleğe alınmayacak yolları her satıra bir tane yazın.
