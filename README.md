# ACpalius

Rust ile yazılmış, sıfırdan, MIT lisanslı barındırma kontrol paneli. Her site kendi Linux kullanıcısı, kendi PHP-FPM servisi ve systemd kafesiyle izole çalışır. Panel yetkisiz (`acpalius-web`), sistem işleri yalnızca root daemon (`acpalius-daemon`) tarafından tipli IPC ile yapılır. Tek doğruluk kaynağı `state.db` (SQLite WAL).

## Kurulum

Boş bir Ubuntu 24.04 sunucuda:

```bash
curl -fsSL https://raw.githubusercontent.com/ACpalius/acpalius/main/install-server.sh | sudo bash
```

Ayrıntılar, seçenekler ve private depo için: [KURULUM.md](KURULUM.md)

## Geliştiriciler için

- Mimari, kurallar ve aşama notları: [bilgiler.md](bilgiler.md)
- Arayüz kılavuzu: [docs/UI-SPEC.md](docs/UI-SPEC.md)
- Kontroller: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`
