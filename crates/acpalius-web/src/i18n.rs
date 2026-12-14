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
    overview: "Overview", "Genel";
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
    sftp_user: "SFTP user", "SFTP kullanıcısı";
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
            _ => None,
        }
    }
}
