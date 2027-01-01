# Sorun giderme

| Belirti | Ne yapmalı |
|---|---|
| Panel açılmıyor | `sudo acpalius-cli health`; `journalctl -u acpalius-web -u acpalius-daemon -n 50` |
| Parolayı unuttum | `sudo acpalius-cli reset-password AD` |
| Telefonu kaybettim | Kurtarma kodu, yoksa `sudo acpalius-cli reset-2fa AD` |
| Güvenlik duvarı dışarıda bıraktı | Bir dakika bekleyin; onaylanmayan değişiklik geri döner |
| Site "Başarısız" | Site sayfasındaki hata iletisi, **Kurulumu yeniden dene** |
| Ayar dosyası bozuldu | `sudo acpalius-cli doctor`, sonra `repair --auto` |
| "Sistem dosyaları değişti" uyarısı | `integrity check`; siz yapmadıysanız sunucuyu ele geçirilmiş sayın |
| Site bir servise bağlanamıyor | Dışarı giden bağlantılar ayarını "kaydet"e çevirip `journalctl -k \| grep acp-egress` |
| Sunucu taşımada bağlanamıyor | Eski sunucunun SSH portu yeni IP'ye açık mı (sağlayıcı güvenlik duvarı dahil); root parolayla girebiliyor mu; [Sunucu taşıma](Sunucu-Tasima) |
| `README.dpkg-new` için bütünlük uyarısı | 1.4.18 öncesinin yanlış alarmı; paneli güncelleyin |
| Yeni sürüm görünmüyor | **Güncelleme** sayfasında denetle düğmesine basın |
| Güncelleme sorunlu | Eski sürüm kendiliğinden döner; **Güncelleme** sayfasındaki günlüğe bakın |

## Başka panelden taşıma
[Taşıma rehberi](https://github.com/ACpalius/acpalius/blob/main/docs/MIGRATE.md).

## Yardım
[Forum](https://www.cpalius.com/tr/forums/forum/acpalius) · [Sorun bildir](https://github.com/ACpalius/acpalius/issues/new/choose)
