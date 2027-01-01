# İzolasyon ve kaynak sınırları

**Yönetim Alanı → İzolasyon** (yönetici). Her sitenin sunucudan en fazla ne alabileceğini belirler.

## Profiller
Profil, hosting paketi gibi adlandırılmış bir sınır kümesidir. **Starter, Standard, Business, Performance** hazır gelir; **Profil ekle** ile kendinizinkini oluşturun. Site bir profili izler ya da **kendi sınırlarını** kullanır. Profili değiştirirken **Onu izleyen sitelere şimdi uygula** seçilebilir; seçilmezse siteler "profilinin gerisinde" görünür.

| Sınır | Anlamı |
|---|---|
| Bellek, İşlemci | Sitenin tüm işleri için birlikte: PHP ve zamanlanmış görevler (işlemcide 100 = bir çekirdek) |
| Süreçler, PHP işçileri | Aynı anda başlatılabilecek süreç ve PHP işçisi |
| Disk, Dosyalar | Alan ve dosya (inode) sayısı |
| Disk payı, okuma/yazma | Disk hızı; pay, siteler yarışırken geçerlidir |
| Aktarım | Aylık trafik |
| Veritabanı bağlantıları, saatlik sorgu | Sitenin veritabanı kullanıcıları için |

## Siteler
Her sitenin bellek ve süreç sınırına ne kadar yaklaştığı, çekirdeğin onu kaç kez durdurduğu, bellek yüzünden süreç kapattığı ya da işlemciyi kıstığı görünür. Sık sınıra takılan siteye daha büyük profil verin.

## Hesaplar
Her hesabın yeni siteleri için **varsayılan profili** ve **bütçesi** (toplam bellek ve disk) vardır. Site yöneticisi kendisine verilenden büyük profil seçemez. Yöneticilerde bütçe yoktur.

## Disk sınırı uygulanmıyorsa
Sitelerin diski kotasız bağlanmışsa uyarı çıkar. [Sunucu kurulumu](Sunucu-Sagligi-ve-Araclar) sayfasındaki **Disk kotalarını aç** düğmesini kullanın.
