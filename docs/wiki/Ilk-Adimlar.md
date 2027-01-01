# İlk adımlar

İlk girişte açılan pencere ve gösterge panelindeki [sunucu kurulumu](Sunucu-Sagligi-ve-Araclar) puanı eksikleri söyler. Önerilen sıra:

## 1. Panele alan adı ve HTTPS verin
**Yönetim Alanı → Ayarlar → Sunucu kimliği**. "Sunucu adı (hostname)" alanına alan adınızı yazın; alanın altında adın bu sunucuyu gösterip göstermediği görünür. Gösteriyorsa **"SSL al ve bu ada geç"** düğmesine basın. Panel HTTPS'e geçer ve 8870 portu kapanır. Elle ayar seçeneğinde port ve kendi sertifikanızı da verebilirsiniz.

> Alan adı verilene kadar panel kendi sertifikasını kullanır ve tarayıcı uyarır; bunu geciktirmeyin.

## 2. İki adımlı girişi açın
Kullanıcı menüsü → **İki adımlı giriş**. Parolanızı girin, QR kodu doğrulama uygulamanıza okutun, kodu yazın. **Kurtarma kodlarını** saklayın: telefonu kaybederseniz her biri bir kez giriş sağlar.

## 3. İsterseniz passkey ekleyin
**Hesap → Passkey'ler**. Parmak izi, yüz tanıma ya da güvenlik anahtarıyla parolasız giriş. HTTPS adı gerektirir.

## 4. Güvenlik duvarını açın
**Yönetim Alanı → Güvenlik**. SSH, 80 ve 443 her zaman açık kalır. Değişikliği bir dakika içinde **"Bu değişikliği koru"** ile onaylamazsanız kendiliğinden geri alınır; böylece kendinizi dışarıda bırakamazsınız.

## 5. İlk sitenizi oluşturun ve yedek kurun
[Siteler](Siteler) ve [Yedekleme](Yedekleme-ve-Tarama).
