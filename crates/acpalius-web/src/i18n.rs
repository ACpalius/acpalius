//! Turkish and English. Templates only ever write `t.<key>`, and a missing
//! translation is a compile error.

use acpalius_core::models::{DatabaseStatus, Framework, JobStatus, SiteStatus};
use axum::http::{HeaderMap, header};

use crate::auth::session::cookie;

macro_rules! texts {
    ($($key:ident: $en:literal, $tr:literal;)+) => {
        #[derive(Debug)]
        pub struct Texts {
            pub code_tag: &'static str,
            $(pub $key: &'static str,)+
        }

        pub const EN: Texts = Texts { code_tag: "en", $($key: $en,)+ };
        pub const TR: Texts = Texts { code_tag: "tr", $($key: $tr,)+ };
    };
}

texts! {
    log_in: "Log in", "Giriş yap";
    log_out: "Log out", "Çıkış yap";
    username: "User name", "Kullanıcı adı";
    password: "Password", "Parola";
    code: "Code from your authenticator app", "Doğrulama uygulamasındaki kod";
    code_if_on: "Only if two-factor login is on.", "Yalnızca iki adımlı giriş açıksa.";
    menu: "Menu", "Menü";
    security: "Security", "Güvenlik";
    settings: "Settings", "Ayarlar";
    language: "Language", "Dil";
    server: "Server", "Sunucu";
    two_factor: "Two-factor login", "İki adımlı giriş";
    two_factor_off: "Off. Logging in needs only your password.",
        "Kapalı. Giriş için yalnızca parolanız istenir.";
    two_factor_on: "On. Logging in needs a code from your authenticator app.",
        "Açık. Giriş için doğrulama uygulamasındaki kod da istenir.";
    turn_on: "Turn on", "Aç";
    turn_off: "Turn off", "Kapat";
    current_password: "Your password", "Parolanız";
    scan_qr: "Scan this with your authenticator app, then enter the code it shows.",
        "Doğrulama uygulamanızla okutun, ardından gösterdiği kodu girin.";
    manual_secret: "Or type this secret into the app", "Ya da bu anahtarı uygulamaya elle girin";
    confirm: "Confirm", "Onayla";
    login_failed: "User name, password or code is wrong.", "Kullanıcı adı, parola veya kod hatalı.";
    login_limited: "Too many attempts. Wait 15 minutes and try again.",
        "Çok fazla deneme yapıldı. 15 dakika bekleyip yeniden deneyin.";
    sites: "Sites", "Siteler";
    api_keys: "API keys", "API anahtarları";
    no_sites: "No sites yet. Create the first one below.",
        "Henüz site yok. İlkini aşağıdan oluşturun.";
    new_site: "New site", "Yeni site";
    domain: "Domain", "Alan adı";
    framework: "Application", "Uygulama";
    framework_generic: "Plain PHP", "Düz PHP";
    php_version: "PHP version", "PHP sürümü";
    memory: "Memory limit (MB)", "Bellek sınırı (MB)";
    cpu: "CPU limit (%, 100 is one core)", "İşlemci sınırı (%, 100 bir çekirdek)";
    create_site: "Create site", "Siteyi oluştur";
    status_pending: "Setting up", "Kuruluyor";
    status_active: "Running", "Çalışıyor";
    status_suspended: "Suspended", "Askıda";
    status_failed: "Failed", "Başarısız";
    job_provision: "Setting up the site", "Site kurulumu";
    job_delete: "Deleting the site", "Site silme";
    job_keys: "Updating SSH keys", "SSH anahtarlarını güncelleme";
    job_other: "Background task", "Arka plan işi";
    job_pending: "waiting", "sırada";
    job_running: "in progress", "sürüyor";
    job_done: "finished", "tamamlandı";
    job_failed: "failed", "başarısız";
    last_task: "Latest task", "Son işlem";
    retry: "Try setup again", "Kurulumu yeniden dene";
    ssh_keys: "SSH keys for SFTP", "SFTP için SSH anahtarları";
    sftp_hint: "Files are reachable over SFTP with a key. Password login is off.",
        "Dosyalara SFTP ile ve anahtarla erişilir. Parola ile giriş kapalıdır.";
    no_keys: "No keys yet. Add one to upload files.",
        "Henüz anahtar yok. Dosya yüklemek için bir tane ekleyin.";
    key_name: "Name", "Ad";
    public_key: "Public key (the .pub line)", "Açık anahtar (.pub satırı)";
    add_key: "Add key", "Anahtarı ekle";
    remove: "Remove", "Kaldır";
    delete_site: "Delete site", "Siteyi sil";
    delete_warning: "This permanently deletes the site, its files, databases and Linux user.",
        "Bu işlem siteyi, dosyalarını, veritabanlarını ve Linux kullanıcısını kalıcı olarak siler.";
    databases: "Databases", "Veritabanları";
    no_databases: "No databases yet.", "Henüz veritabanı yok.";
    database_engine: "Engine", "Motor";
    database_name: "Database name", "Veritabanı adı";
    database_name_hint: "Lowercase letters, digits and _. The site prefix is added for you.",
        "Küçük harf, rakam ve _. Site ön eki kendiliğinden eklenir.";
    create_database: "Create database", "Veritabanı oluştur";
    password_once: "Copy the password now. It is not shown again.",
        "Parolayı şimdi kopyalayın. Bir daha gösterilmeyecek.";
    host: "Host", "Sunucu";
    port: "Port", "Port";
    database_user: "User", "Kullanıcı";
    new_password: "New password", "Yeni parola";
    type_name: "Type the database name to delete it", "Silmek için veritabanı adını yazın";
    delete: "Delete", "Sil";
    db_pending: "Setting up", "Kuruluyor";
    db_active: "Ready", "Hazır";
    db_failed: "Failed", "Başarısız";
    db_deleting: "Being deleted", "Siliniyor";
    cache: "Cache", "Önbellek";
    redis_intro: "This site's own Redis. It is reached through a socket only this site can open, and it has no TCP port.",
        "Siteye özel Redis. Yalnızca bu sitenin açabildiği bir soketten erişilir; TCP portu yoktur.";
    redis_enable: "Run Redis for this site", "Bu site için Redis çalıştır";
    redis_memory: "Memory for data (MB)", "Veri için bellek (MB)";
    redis_socket: "Socket path", "Soket yolu";
    save: "Save", "Kaydet";
    job_databases: "Updating databases", "Veritabanlarını güncelleme";
    job_redis: "Updating Redis", "Redis'i güncelleme";
    type_domain: "Type the domain to confirm", "Onaylamak için alan adını yazın";
    new_api_key: "New API key", "Yeni API anahtarı";
    no_api_keys: "No API keys yet.", "Henüz API anahtarı yok.";
    scope: "Permission", "Yetki";
    scope_read: "Read only", "Yalnızca okuma";
    scope_write: "Read and change", "Okuma ve değiştirme";
    allowed_ips: "Allowed IP addresses", "İzin verilen IP adresleri";
    allowed_ips_hint: "Separated by commas. Empty allows any address.",
        "Virgülle ayırın. Boş bırakılırsa her adrese izin verilir.";
    any_address: "any address", "her adres";
    create_key: "Create key", "Anahtar oluştur";
    token_once: "Copy this key now. It is not shown again.",
        "Anahtarı şimdi kopyalayın. Bir daha gösterilmeyecek.";
    last_used: "Last used", "Son kullanım";
    never: "never", "hiç";
    daemon_ok: "Server agent is running", "Sunucu hizmeti çalışıyor";
    daemon_down: "The server agent is not responding. Changes wait until it is back.",
        "Sunucu hizmeti yanıt vermiyor. Değişiklikler o dönene kadar bekler.";
    error_exists: "That already exists, or the site is being deleted.",
        "Bu kayıt zaten var ya da site silinmek üzere.";
    error_invalid: "Check the values: something is not allowed.",
        "Değerleri kontrol edin: izin verilmeyen bir değer var.";
    error_invalid_key: "That is not a usable public key. Paste the .pub line of an Ed25519, ECDSA or RSA (2048 bits or more) key.",
        "Bu kullanılabilir bir açık anahtar değil. Ed25519, ECDSA veya RSA (en az 2048 bit) anahtarının .pub satırını yapıştırın.";
    error_confirm: "The domain did not match. Nothing was deleted.",
        "Alan adı eşleşmedi. Hiçbir şey silinmedi.";
    error_password: "The password is wrong.", "Parola hatalı.";
    error_confirm_name: "The name did not match. Nothing was deleted.",
        "Ad eşleşmedi. Hiçbir şey silinmedi.";
    error_not_installed: "That service is not installed on this server.",
        "Bu hizmet sunucuda kurulu değil.";
    error_code: "The code is wrong or already used. Enter the newest one.",
        "Kod hatalı ya da kullanılmış. En yeni kodu girin.";
    dashboard: "Dashboard", "Gösterge paneli";
    admin_area: "Admin Area", "Yönetim Alanı";
    services: "Installed services", "Kurulu hizmetler";
    site_user: "Site user", "Site kullanıcısı";
    ip_address: "IP address", "IP adresi";
    file_manager: "File Manager", "Dosya Yöneticisi";
    cron_jobs: "Cron Jobs", "Zamanlanmış Görevler";
    logs: "Logs", "Günlükler";
    domain_settings: "Domain settings", "Alan adı ayarları";
    root_directory: "Root directory", "Kök dizin";
    root_directory_hint: "The folder the web server serves. Empty serves current/ itself.", "Web sunucusunun yayınladığı klasör. Boş bırakılırsa current/ yayınlanır.";
    site_user_settings: "Site user settings", "Site kullanıcısı ayarları";
    sftp_command: "Command", "Komut";
    php_settings: "PHP settings", "PHP ayarları";
    directives: "Additional configuration directives", "Ek yapılandırma yönergeleri";
    directives_hint: "One name = value per line. Settings the panel manages, and ones that load code or move files outside the site, are refused.", "Her satıra bir ad = değer. Panelin yönettiği ayarlar ile kod yükleyen veya dosyaları site dışına taşıyanlar kabul edilmez.";
    flush_cache: "Flush cache", "Önbelleği temizle";
    flush_hint: "Deletes every key in this site's Redis.", "Bu sitenin Redis'indeki tüm anahtarları siler.";
    vhost_generated: "Generated by the panel", "Panel üretiyor";
    vhost_custom: "Edited by hand", "Elle düzenlendi";
    vhost_intro: "Only server blocks of this site's own domain and folders are accepted. The text is checked, then tested with openresty -t before it takes effect.", "Yalnızca bu sitenin alan adı ve klasörlerine ait server blokları kabul edilir. Metin denetlenir, sonra yürürlüğe girmeden önce openresty -t ile sınanır.";
    vhost_custom_notice: "While the vhost is edited by hand, the root directory and PHP limits do not change it.", "Vhost elle düzenlenmişken kök dizin ve PHP sınırları onu değiştirmez.";
    vhost_missing: "The vhost is not written yet. It appears once the site is set up.", "Vhost henüz yazılmadı. Site kurulunca burada görünür.";
    validate_and_save: "Check and save", "Denetle ve kaydet";
    vhost_reset: "Go back to the generated vhost", "Panelin ürettiği vhost'a dön";
    coming_soon: "Coming soon", "Yakında";
    phase: "Phase", "Faz";
    soon_ssl: "DNS records and Let's Encrypt certificates through Cloudflare.", "Cloudflare üzerinden DNS kayıtları ve Let's Encrypt sertifikaları.";
    soon_security: "Firewall, CrowdSec and web application firewall rules for this site.", "Bu siteye özel güvenlik duvarı, CrowdSec ve web uygulama güvenlik duvarı kuralları.";
    soon_cron: "Scheduled tasks and queue workers that run as the site's user.", "Site kullanıcısıyla çalışan zamanlanmış görevler ve kuyruk işçileri.";
    soon_logs: "Access, error and PHP logs of this site.", "Bu sitenin erişim, hata ve PHP günlükleri.";
    users: "Users", "Kullanıcılar";
    system_settings: "System settings", "Sistem ayarları";
    on: "on", "açık";
    off: "off", "kapalı";
    new_user: "New administrator", "Yeni yönetici";
    add_user: "Add administrator", "Yönetici ekle";
    change_password: "Change password", "Parolayı değiştir";
    repeat_password: "New password again", "Yeni parola (tekrar)";
    server_ip: "Server IP address", "Sunucu IP adresi";
    server_ip_hint: "Shown with each site and in SFTP details. Empty uses the detected address.", "Her sitede ve SFTP bilgilerinde gösterilir. Boş bırakılırsa algılanan adres kullanılır.";
    fm_home: "Site folder", "Site klasörü";
    fm_path: "Current folder", "Bulunulan klasör";
    fm_up: "Up", "Üst klasör";
    fm_refresh: "Refresh", "Yenile";
    fm_upload: "Upload", "Yükle";
    fm_new_file: "New file", "Yeni dosya";
    fm_new_folder: "New folder", "Yeni klasör";
    fm_edit: "Edit", "Düzenle";
    fm_download: "Download", "İndir";
    fm_rename: "Rename", "Yeniden adlandır";
    fm_permissions: "Permissions", "İzinler";
    fm_compress: "Compress", "Sıkıştır";
    fm_extract: "Extract", "Arşivden çıkar";
    fm_select_all: "Select all", "Tümünü seç";
    fm_name: "Name", "Ad";
    fm_size: "Size", "Boyut";
    fm_modified: "Modified", "Değiştirilme";
    fm_empty: "This folder is empty.", "Bu klasör boş.";
    fm_drop_hint: "Drop files or folders here to upload.", "Yüklemek için dosya veya klasörleri buraya bırakın.";
    fm_format: "Archive format", "Arşiv biçimi";
    fm_cancel: "Cancel", "Vazgeç";
    fm_close: "Close", "Kapat";
    fm_mode_hint: "Three digits from 0 to 7, such as 644 for files and 755 for folders.", "0-7 arası üç rakam; dosyalar için 644, klasörler için 755 gibi.";
    fm_destination: "Folder to extract into. A dot means this folder.", "Çıkarılacak klasör. Nokta bu klasör demektir.";
    fm_confirm_delete: "Delete these for good?", "Bunlar kalıcı olarak silinsin mi?";
    fm_confirm_replace: "Replace what is already there?", "Var olanların üzerine yazılsın mı?";
    fm_discard: "Close without saving your changes?", "Değişiklikler kaydedilmeden kapatılsın mı?";
    fm_too_large: "Too large to edit here. Download it instead.", "Burada düzenlemek için çok büyük. İndirebilirsiniz.";
    fm_binary: "Not a text file.", "Metin dosyası değil.";
    fm_saved: "Saved", "Kaydedildi";
    fm_uploading: "Uploading", "Yükleniyor";
    fm_working: "Working…", "İşleniyor…";
    fm_bad_name: "A name cannot be empty, ., .. or contain /.", "Ad boş, . veya .. olamaz ve / içeremez.";
    fm_not_found: "That file or folder is not there.", "Bu dosya veya klasör yok.";
    fm_exists: "Something with that name already exists.", "Bu adda bir öğe zaten var.";
    fm_refused: "That is not allowed.", "Buna izin verilmiyor.";
    job_apply: "Applying site settings", "Site ayarlarını uygulama";
    job_flush: "Flushing the cache", "Önbelleği temizleme";
    error_password_length: "A password needs 12 to 256 characters.", "Parola 12 ile 256 karakter arasında olmalıdır.";
    error_self: "You cannot remove your own account.", "Kendi hesabınızı kaldıramazsınız.";
    error_repeat: "The new passwords did not match.", "Yeni parolalar eşleşmedi.";
}

/// The cookie set by the language switch wins over the browser's preference.
pub fn from_request(headers: &HeaderMap) -> &'static Texts {
    let choice = cookie(headers, "acp_lang").or_else(|| {
        headers
            .get(header::ACCEPT_LANGUAGE)
            .and_then(|value| value.to_str().ok())
    });
    match choice {
        Some(value) if value.starts_with("tr") => &TR,
        _ => &EN,
    }
}

impl Texts {
    pub fn site_status(&self, status: &SiteStatus) -> &'static str {
        match status {
            SiteStatus::Pending => self.status_pending,
            SiteStatus::Active => self.status_active,
            SiteStatus::Suspended => self.status_suspended,
            SiteStatus::Failed => self.status_failed,
        }
    }

    pub fn database_status(&self, status: &DatabaseStatus) -> &'static str {
        match status {
            DatabaseStatus::Pending => self.db_pending,
            DatabaseStatus::Active => self.db_active,
            DatabaseStatus::Failed => self.db_failed,
            DatabaseStatus::Deleting => self.db_deleting,
        }
    }

    pub fn job_status(&self, status: &JobStatus) -> &'static str {
        match status {
            JobStatus::Pending => self.job_pending,
            JobStatus::Running => self.job_running,
            JobStatus::Done => self.job_done,
            JobStatus::Failed => self.job_failed,
        }
    }

    pub fn job_kind(&self, job_type: &str) -> &'static str {
        match job_type {
            "provision_site" => self.job_provision,
            "delete_site" => self.job_delete,
            "sync_ssh_keys" => self.job_keys,
            "sync_databases" => self.job_databases,
            "sync_redis" => self.job_redis,
            "apply_site" => self.job_apply,
            "flush_redis" => self.job_flush,
            _ => self.job_other,
        }
    }

    pub fn framework_name(&self, framework: &Framework) -> &'static str {
        match framework {
            Framework::Generic => self.framework_generic,
            Framework::Laravel => "Laravel",
            Framework::Symfony => "Symfony",
        }
    }

    /// Text of an `?error=` code. Unknown codes show nothing, so the address
    /// bar cannot put words on the page.
    pub fn error(&self, code: &str) -> Option<&'static str> {
        match code {
            "exists" => Some(self.error_exists),
            "invalid" => Some(self.error_invalid),
            "invalid_key" => Some(self.error_invalid_key),
            "confirm" => Some(self.error_confirm),
            "password" => Some(self.error_password),
            "confirm_name" => Some(self.error_confirm_name),
            "not_installed" => Some(self.error_not_installed),
            "code" => Some(self.error_code),
            "limited" => Some(self.login_limited),
            "password_length" => Some(self.error_password_length),
            "self" => Some(self.error_self),
            "repeat" => Some(self.error_repeat),
            _ => None,
        }
    }
}
