# API ve komut satırı

## API anahtarı
**Yönetim Alanı → Güvenlik → API anahtarları**: yalnızca okuma ya da okuma ve değiştirme, izin verilen IP adresleri. Anahtar bir kez gösterilir.

```bash
curl -H "Authorization: Bearer acp_..." https://panel.ornek.com/api/v1/sites
```

## Uçlar (`/api/v1`)

| Uç | İşlev |
|---|---|
| `GET /sites`, `POST /sites` | Listele, oluştur |
| `GET /sites/{id}`, `DELETE /sites/{id}` | Bilgi, sil |
| `POST /sites/{id}/suspend`, `/resume` | Askıya al, aç |
| `PUT /sites/{id}/limits` | Kaynak sınırları |
| `POST /sites/{id}/sso` | Site yöneticisi için 5 dakikalık tek kullanımlık giriş bağlantısı |
| `GET/POST /sites/{id}/ssh-keys`, `DELETE .../{key_id}` | SFTP anahtarları |
| `GET/POST /sites/{id}/databases`, `DELETE .../{database_id}` | Veritabanları |
| `GET/PUT /sites/{id}/redis` | Redis |
| `GET /jobs/{id}` | İşin durumu |
| `GET /metrics` | Prometheus biçiminde ölçümler |
| `GET /openapi.json` | API tanımı |

Değişiklikler sıraya alınır; dönen `job_id` ile izlenir. WHMCS gibi sistemler için: oluştur, askıya al, aç, sınır değiştir, sil ve `sso`.

## Komut satırı (`sudo acpalius-cli ...`)

| Komut | İşlev |
|---|---|
| `health`, `doctor` | Durum, bilinen bozuklukları ara |
| `import ALANADI --files KLASÖR [--sql DOSYA]` | Başka sunucudan site taşıma (`--php`, `--memory`) |
| `repair --auto` | Güvenli onarımlar |
| `repair --all --yes` / `rebuild-all` | Tüm dosyaları veritabanından yeniden yaz |
| `update`, `update --check` | Güncelle, yalnızca denetle |
| `create-admin AD`, `reset-password AD`, `reset-2fa AD` | Hesap kurtarma |
| `setup-token` | İlk kurulum adresi |
| `uninstall [--keep-data]` | ACpalius'u sunucudan kaldır |
| `users list`, `users delete AD [--yes]` | Panel hesapları |
| `sites list`, `sites delete ALANADI [--yes]` | Siteler |
| `sites lets-encrypt ALANADI [--no-www] [--dns]` | Let's Encrypt sertifikası |
| `sites install-certificate ALANADI --private-key D --certificate D` | Elinizdeki sertifikayı kurar |
| `secret-key export` / `import` | Gizli anahtar |
| `integrity check` / `accept` | Dosya bütünlüğü |

Tüm komutlar ve CloudPanel `clpctl` komutlarının karşılıkları: [CLI.tr.md](../CLI.tr.md).
