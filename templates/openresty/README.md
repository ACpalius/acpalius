# ACpalius OpenResty templates · OpenResty şablonları

MIT licensed, written from scratch. Each file is a compile-time [Askama](https://github.com/askama-rs/askama) template; the daemon renders one per site from `state.db`, writes it to `.conf.tmp`, tests it with `openresty -t` and only then renames it into place.
MIT lisanslı, sıfırdan yazıldı. Her dosya derleme zamanında denetlenen bir [Askama](https://github.com/askama-rs/askama) şablonudur. Daemon `state.db`'den bir şablonu siteye göre üretir, `.conf.tmp` dosyasına yazar, `openresty -t` ile sınar, ancak sonra yerine taşır.

| Template · Şablon | Site kind · Site türü | PHP | What it does · Ne yapar |
|---|---|---|---|
| `site.conf` | PHP (generic, Laravel, Symfony) | FPM | The base. Front controller, symlink refusal, FastCGI cache, security locks. / Temel şablon: ön denetleyici, bağ reddi, FastCGI önbelleği, güvenlik kilitleri. |
| `wordpress.conf` | WordPress | FPM | Extends `site.conf`; no PHP in `uploads`, hides `wp-config.php`, logs and readme files. / `site.conf`'u genişletir; `uploads` içinde PHP yok, `wp-config.php`, günlükler ve readme gizli. |
| `static.conf` | Static HTML · Statik HTML | none · yok | Extends `site.conf`; files only, every `.php` is a 404. / `site.conf`'u genişletir; yalnızca dosya, her `.php` 404. |
| `proxy.conf` | Reverse proxy · Ters vekil | none · yok | Standalone; sends every request to one upstream, keeps WebSocket upgrades. / Bağımsız; her isteği tek bir hedefe yollar, WebSocket yükseltmelerini korur. |

## Making your own · Kendi şablonunu yazmak

A CMS template is a few lines on top of `site.conf`. It overrides blocks:
Bir CMS şablonu, `site.conf` üzerine birkaç satırdır. Blokları değiştirir:

| Block · Blok | Replaces · Yerine geçer |
|---|---|
| `deny` | Paths the web must never serve. / Web'in asla sunmaması gereken yollar. |
| `front` | The `location /` that picks the file or the front controller. / Dosyayı ya da ön denetleyiciyi seçen `location /`. |
| `php` | How `.php` files are handled. / `.php` dosyalarının işlenişi. |

```jinja
{% extends "openresty/site.conf" %}

{% block deny %}
    # Drupal: nothing under these folders is served as code.
    location ~* ^/sites/[^/]+/files/.*\.php$ { return 404; }
    location ~ ^/(core|vendor)/.*\.(inc|install|module|theme|yml)$ { return 404; }
{% endblock %}
```

### Variables · Değişkenler

`domain`, `document_root`, `home_dir`, `log_dir`, `max_body_mb`, `socket` (PHP kinds), `upstream` (proxy). Values are validated Rust types before they reach a template; a template never receives text that came from a form.
Değerler şablona varmadan önce doğrulanmış Rust tipleridir; şablon asla bir formdan gelen ham metin almaz.

### Rules every template keeps · Her şablonun uyduğu kurallar

- `disable_symlinks if_not_owner from=/home/<site_user>`: a link a site user makes cannot reach another site. / Site kullanıcısının yaptığı bir bağ başka siteye ulaşamaz.
- Logs go to `/var/log/acpalius/site_<id>/`, owned by root, never into the site's folder. / Günlükler root'a ait `/var/log/acpalius/site_<id>/` altına gider, site klasörüne değil.
- No `try_files` in `location /` of a PHP site: a refused link must be a 403, not the front controller. / PHP sitesinde `location /` içinde `try_files` yok: reddedilen bağ 403 olmalı.
