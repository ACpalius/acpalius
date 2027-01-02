//! Turkish and English. Templates only ever write `t.<key>`, and a missing
//! translation is a compile error.

use acpalius_core::admin::ServiceAction;
use acpalius_core::models::{DatabaseStatus, Framework, JobStatus, Profile, SiteKind, SiteStatus};
use axum::http::{HeaderMap, header};

use crate::auth::session::cookie;

macro_rules! texts {
    ($($key:ident: $en:literal, $tr:literal;)+) => {
        #[derive(Debug)]
        pub struct Texts {
            pub code_tag: &'static str,
            $(pub $key: &'static str,)+
        }

        impl Texts {
            /// A text by the name a template uses, for the panel search.
            pub fn lookup(&self, key: &str) -> Option<&'static str> {
                match key {
                    $(stringify!($key) => Some(self.$key),)+
                    _ => None,
                }
            }
        }

        pub const EN: Texts = Texts { code_tag: "en", $($key: $en,)+ };
        pub const TR: Texts = Texts { code_tag: "tr", $($key: $tr,)+ };
    };
}

texts! {
    log_in: "Log in", "Giriş yap";
    root_login_title: "Sign in with the server's root login", "Sunucunun root girişiyle oturum aç";
    root_login_text: "When this is on, the user name root and the server's own root password also sign in to the panel, as an administrator. Nothing is stored: the daemon checks the password against the system each time.", "Açıkken, kullanıcı adı root ve sunucunun kendi root parolası da panele yönetici olarak giriş yapar. Hiçbir şey saklanmaz: daemon parolayı her seferinde sistemden doğrular.";
    root_login_warning: "Not recommended. The root password is the key to the whole server, and the panel's login page is open to the internet until you give it a domain with HTTPS: over plain HTTP the password travels unencrypted. Leave this off unless you know why you need it.", "Önerilmez. Root parolası tüm sunucunun anahtarıdır ve panelin giriş sayfası HTTPS'li bir alan adı verene kadar internete açıktır: düz HTTP'de parola şifrelenmeden gider. Neden gerektiğini bilmiyorsanız kapalı tutun.";
    root_login_allow: "Allow root sign-in", "Root girişine izin ver";
    setup_title: "Create the administrator", "Yönetici hesabını oluştur";
    setup_closed: "This page opens only with the address the installer printed. To get a new one, run this on the server as root and add the result to /setup?token=", "Bu sayfa yalnızca kurulumun yazdığı adresle açılır. Yenisini almak için sunucuda root olarak şunu çalıştırın ve çıktısını /setup?token= sonuna ekleyin";
    setup_intro: "This panel has no account yet. Choose the name and password you will sign in with.", "Bu panelde henüz hesap yok. Giriş yapacağınız adı ve parolayı siz belirleyin.";
    setup_username_hint: "3 to 32 characters: a-z, 0-9, dot, dash or underscore; it starts with a letter.", "3 ile 32 karakter: a-z, 0-9, nokta, tire veya alt çizgi; harfle başlar.";
    setup_password_hint: "12 to 256 characters.", "12 ile 256 karakter.";
    setup_again: "Repeat the password", "Parolayı tekrar yazın";
    setup_create: "Create account and sign in", "Hesabı oluştur ve giriş yap";
    setup_warning: "This page closes for good once the account exists. Until a panel domain with HTTPS is set, the sign-in travels without encryption: do this step now, then set the domain under Settings.", "Hesap oluşunca bu sayfa kalıcı olarak kapanır. HTTPS'li bir panel alan adı verilene kadar giriş şifrelenmeden gider: bu adımı hemen yapın, sonra Ayarlar'dan alan adını verin.";
    setup_bad_username: "That user name is not allowed. Use 3 to 32 characters: a-z, 0-9, dot, dash or underscore, starting with a letter.", "Bu kullanıcı adı olmaz. 3 ile 32 karakter kullanın: a-z, 0-9, nokta, tire veya alt çizgi; harfle başlamalı.";
    setup_mismatch: "The two passwords differ.", "İki parola birbirinden farklı.";
    setup_short: "The password needs 12 to 256 characters.", "Parola 12 ile 256 karakter arasında olmalı.";
    log_out: "Log out", "Çıkış yap";
    username: "User name", "Kullanıcı adı";
    password: "Password", "Parola";
    code: "Code from your authenticator app", "Doğrulama uygulamasındaki kod";
    code_if_on: "Only if two-factor login is on.", "Yalnızca iki adımlı giriş açıksa.";
    menu: "Menu", "Menü";
    account_settings: "Account settings", "Hesap ayarları";
    two_factor_menu: "2FA security", "İki adımlı giriş";
    jobs_active: "Background jobs in progress", "Süren arka plan işleri";
    backups: "Backups", "Yedekler";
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
    type_to_confirm: "To confirm, type:", "Onaylamak için şunu yazın:";
    copy: "Copy", "Kopyala";
    copied: "Copied!", "Kopyalandı!";
    generate_password: "Generate a strong password", "Güçlü parola üret";
    runtime: "Runtime", "Çalışma ortamı";
    manage: "Manage", "Yönet";
    redis_connect_title: "Connection details", "Bağlantı bilgileri";
    redis_connect_hint: "Enter these in your CMS or framework to use this Redis as its cache. The connection is a Unix socket only this site can open, so it needs no password and has no network port.", "Bu Redis'i önbellek olarak kullanmak için bu bilgileri CMS'inize ya da framework'ünüze girin. Bağlantı yalnızca bu sitenin açabildiği bir Unix soketidir; parola gerekmez ve ağ portu yoktur.";
    redis_type: "Connection type", "Bağlantı türü";
    redis_type_value: "Unix socket", "Unix soketi";
    redis_host: "Host (socket path)", "Sunucu (soket yolu)";
    redis_no_port: "no TCP port", "TCP portu yok";
    redis_no_password: "none needed", "gerekmez";
    ssl_own_tab: "Own certificate", "Kendi sertifikam";
    fm_copy_dir: "Copy path", "Yolu kopyala";
    fm_copy_dir_hint: "Copies the full path of the open folder", "Açık klasörün tam yolunu kopyalar";
    limits_column: "Limits", "Sınırlar";
    limits_title: "Memory, CPU, disk and monthly transfer limits", "Bellek, işlemci, disk ve aylık aktarım sınırları";
    root_path: "Root path", "Kök dizin";
    live_usage: "Live cage usage", "Kafesin anlık kullanımı";
    delete_database_warning: "The database, its user and everything in it are deleted.",
        "Veritabanı, kullanıcısı ve içindeki her şey silinir.";
    delete_user_warning: "This person can no longer log in to the panel.",
        "Bu kişi artık panele giriş yapamaz.";
    cancel: "Cancel", "Vazgeç";
    close: "Close", "Kapat";
    stop_service_warning: "Whatever depends on this service stops working until it runs again.",
        "Bu servise bağlı her şey, servis yeniden çalışana dek durur.";
    login_failed: "User name, password or code is wrong.", "Kullanıcı adı, parola veya kod hatalı.";
    login_limited: "Too many attempts. Wait 15 minutes and try again.",
        "Çok fazla deneme yapıldı. 15 dakika bekleyip yeniden deneyin.";
    sites: "Sites", "Siteler";
    api_keys: "API keys", "API anahtarları";
    no_sites: "No sites yet. Create the first one with New site.",
        "Henüz site yok. İlk siteyi Yeni site düğmesiyle oluşturun.";
    new_site: "New site", "Yeni site";
    add_site: "New site", "Yeni site";
    assigned_user: "Assigned user", "Atanan kullanıcı";
    all_users: "All users", "Tüm kullanıcılar";
    assign_to_user: "Assign to a site manager (optional)", "Site yöneticisine ata (isteğe bağlı)";
    no_user_assignment: "Do not assign a user", "Atama yapma";
    assign_user_hint: "Leave blank to keep this site visible to administrators only.",
        "Siteyi yalnızca yöneticilerin görebilmesi için boş bırakın.";
    site_filters: "Filter sites", "Siteleri filtrele";
    search_domain_site_user: "Search domain or site user", "Alan adı veya site kullanıcısında ara";
    all_statuses: "All statuses", "Tüm durumlar";
    all_applications: "All applications", "Tüm uygulamalar";
    clear_filters: "Clear filters", "Filtreleri temizle";
    unassigned: "Unassigned", "Atanmamış";
    no_filter_results: "No sites match these filters.", "Filtrelerle eşleşen site yok.";
    rows_per_page: "Rows per page", "Sayfa başına satır";
    pagination: "Site list pages", "Site listesi sayfaları";
    previous: "Previous", "Önceki";
    next: "Next", "Sonraki";
    showing: "Showing", "Gösterilen";
    of: "of", "/";
    site_count_label: "sites", "site";
    domain: "Domain", "Alan adı";
    new_site_backup: "Back this site up automatically every day", "Bu siteyi her gün otomatik yedekle";
    new_site_backup_hint: "Kept on this server, the last five. Change it later on the site's Backups tab; add S3 or R2 under Admin Area > Backups.", "Bu sunucuda saklanır, son beş yedek. Sonra sitenin Yedekler sekmesinden değiştirebilirsiniz; S3 veya R2 için Yönetim Alanı > Yedekler.";
    domain_pattern_hint: "Type a domain name such as example.com: lowercase letters, digits and '-', at least two parts.", "example.com gibi bir alan adı yazın: küçük harf, rakam ve '-', en az iki bölüm.";
    framework: "Application", "Uygulama";
    framework_generic: "Pure PHP", "Saf PHP";
    framework_hint: "The web folder, closed paths and addresses the program expects. Use it when you bring the files yourself. WHMCS also needs ionCube Loader, which the panel does not install.", "Programın beklediği web klasörü, kapalı yollar ve adres kuralları. Dosyaları kendiniz getireceğiniz zaman seçin. WHMCS ayrıca ionCube Loader ister, panel onu kurmaz.";
    new_site_scan: "Scan this site for malware every day", "Bu siteyi her gün zararlı yazılıma karşı tara";
    scan_daily: "Scan this site every day", "Bu siteyi her gün tara";
    site_type: "Site type", "Site türü";
    site_type_php: "PHP site", "PHP sitesi";
    site_type_wordpress: "WordPress site", "WordPress sitesi";
    site_type_static: "Static HTML", "Statik HTML";
    site_type_proxy: "Reverse proxy", "Ters vekil (reverse proxy)";
    site_type_hint: "WordPress is installed from the site's dashboard after it is created. A static site and a reverse proxy run no PHP.",
        "WordPress, site oluşturulduktan sonra sitenin gösterge panelinden kurulur. Statik site ve ters vekil PHP çalıştırmaz.";
    upstream: "Upstream address", "Hedef adres";
    upstream_hint: "Where the requests go, for example http://203.0.113.10:3000. Only a public address is accepted, never this server itself.",
        "İsteklerin gideceği yer, örneğin http://203.0.113.10:3000. Yalnızca genel bir adres kabul edilir, bu sunucunun kendisi olmaz.";
    runtime_static: "Static files, no PHP", "Statik dosyalar, PHP yok";
    runtime_proxy: "Reverse proxy to", "Ters vekil, hedef:";
    tools_title: "Tools", "Araçlar";
    help_title: "Help", "Yardım";
    tools_intro: "Occasional jobs for the server. Nothing here runs by itself.",
        "Sunucu için ara sıra yapılan işler. Burada hiçbir şey kendiliğinden çalışmaz.";
    tool_updates_text: "Update the panel, the services it uses (PHP, MariaDB, OpenResty and more) and the operating system. Each has its own check and update button.",
        "Paneli, kullandığı servisleri (PHP, MariaDB, OpenResty ve diğerleri) ve işletim sistemini güncelleyin. Her birinin ayrı denetle ve güncelle düğmesi vardır.";
    tool_backups_text: "Where backups are kept, when they run, and the backups of every site. Restore or download one.",
        "Yedeklerin nerede tutulacağı, ne zaman alınacağı ve tüm sitelerin yedekleri. Birini geri yükleyin veya indirin.";
    tool_cleanup_text: "Free disk space by removing old logs, temporary files and caches. You see what goes before it goes; sites and databases are never touched.",
        "Eski günlükleri, geçici dosyaları ve önbellekleri silerek yer açın. Silinecekleri önceden görürsünüz; siteler ve veritabanları asla etkilenmez.";
    tool_migrate_text: "Bring the sites of another server or panel here, with their files and databases.",
        "Başka bir sunucunun veya panelin sitelerini dosyaları ve veritabanlarıyla buraya taşıyın.";
    cleanup_title: "Clean up", "Temizlik";
    cleanup_intro: "Tick what to clean. Only the places listed here are looked at; nothing else on the server is changed.",
        "Temizlenecekleri işaretleyin. Yalnızca burada yazan yerlere bakılır; sunucudaki başka hiçbir şey değişmez.";
    cleanup_what: "What", "Ne";
    cleanup_size: "Can be freed", "Açılabilecek yer";
    cleanup_files: "files", "dosya";
    cleanup_run: "Clean the ticked", "İşaretlileri temizle";
    cleanup_again: "Look again", "Yeniden bak";
    cleanup_done: "Freed", "Açılan yer";
    cleanup_confirm: "Remove what is ticked? This cannot be undone.",
        "İşaretlenenler silinsin mi? Bu geri alınamaz.";
    cleanup_no_answer: "The background service did not answer.",
        "Arka plan servisi yanıt vermedi.";
    cleanup_kept: "Never touched: sites and their files, databases, backups, the panel's data, the system's programs and settings.",
        "Asla dokunulmaz: siteler ve dosyaları, veritabanları, yedekler, panelin verisi, sistemin programları ve ayarları.";
    cleanup_journal: "System journal", "Sistem günlüğü";
    cleanup_journal_text: "Journal entries older than 7 days.", "7 günden eski günlük kayıtları.";
    cleanup_apt: "Package downloads", "İndirilmiş paketler";
    cleanup_apt_text: "Installer files apt keeps after installing. They are downloaded again if needed.",
        "apt'nin kurulumdan sonra sakladığı kurulum dosyaları. Gerekirse yeniden indirilir.";
    cleanup_logs: "Old rotated logs", "Eski döndürülmüş günlükler";
    cleanup_logs_text: "Compressed and numbered logs in /var/log that are older than 30 days. The log being written stays.",
        "/var/log içinde 30 günden eski sıkıştırılmış ve numaralı günlükler. Yazılmakta olan günlük kalır.";
    cleanup_tmp: "Temporary files", "Geçici dosyalar";
    cleanup_tmp_text: "Files left in /tmp and /var/tmp for more than 3 days.",
        "/tmp ve /var/tmp içinde 3 günden uzun süredir duran dosyalar.";
    cleanup_crashes: "Crash reports", "Çökme raporları";
    cleanup_crashes_text: "Crash reports and core dumps older than 7 days.",
        "7 günden eski çökme raporları ve bellek dökümleri.";
    cleanup_downloads: "Unfetched backup downloads", "Alınmamış yedek indirmeleri";
    cleanup_downloads_text: "Backup files prepared for download more than a day ago.",
        "Bir günden önce indirilmek üzere hazırlanmış yedek dosyaları.";
    dns_title: "DNS servers", "DNS sunucuları";
    dns_text: "The servers this server asks to find addresses. Choose a public one, or enter your own. The panel tries the change and goes back if nothing answers.",
        "Bu sunucunun adres sorarken kullandığı sunucular. Herkese açık birini seçin veya kendinizinkini yazın. Panel değişikliği dener, yanıt gelmezse eskisine döner.";
    dns_system: "The network's own (default)", "Ağın kendi ayarı (varsayılan)";
    dns_custom: "Own servers", "Kendi sunucularım";
    dns_custom_hint: "Up to four addresses, IPv4 or IPv6, separated by spaces or commas. Used only with \"Own servers\".",
        "En fazla dört adres, IPv4 veya IPv6, boşluk veya virgülle ayrılmış. Yalnızca \"Kendi sunucularım\" seçiliyken kullanılır.";
    app_label: "Application", "Uygulama";
    app_installing: "installing…", "kuruluyor…";
    app_new_site_hint: "At least 12 characters. It is not stored: note it before you add the site. The installation takes a few minutes and you are notified when it is done.",
        "En az 12 karakter. Saklanmaz: siteyi eklemeden önce not edin. Kurulum birkaç dakika sürer, bittiğinde bildirim alırsınız.";
    error_app_php: "The application needs a newer PHP version.",
        "Bu uygulama daha yeni bir PHP sürümü istiyor.";
    updates_title: "Updates", "Güncelleme";
    updates_packages: "Services and packages", "Servis ve paketler";
    updates_os: "Operating system", "İşletim sistemi";
    updates_os_hint: "The other packages of Ubuntu. A new Ubuntu release is never installed from here.",
        "Ubuntu'nun diğer paketleri. Buradan yeni bir Ubuntu sürümüne geçilmez.";
    update_started: "The update has started. You can leave this page; the panel notifies you when it is done.",
        "Güncelleme başlatıldı. Bu sayfadan ayrılabilirsiniz; bittiğinde bildirim göndereceğiz.";
    packages_title: "System updates", "Güncelleme sistemi";
    packages_hint: "PHP, the web server, the databases and the other packages the panel relies on. Each can be updated on its own as soon as its repository publishes a new version. Settings you changed are kept and nothing is removed.",
        "PHP, web sunucusu, veritabanları ve panelin dayandığı diğer paketler. Deposu yeni sürüm yayınlar yayınlamaz her biri ayrı ayrı güncellenebilir. Değiştirdiğin ayarlar korunur, hiçbir paket kaldırılmaz.";
    packages_upgrade: "Update", "Güncelle";
    packages_security: "security", "güvenlik";
    packages_confirm: "The service restarts after the update, so sites stop answering for a moment. Continue?",
        "Güncellemeden sonra servis yeniden başlar; siteler kısa süre yanıt vermez. Devam edilsin mi?";
    packages_reboot: "The server needs a restart for an update to take effect (usually a new kernel).",
        "Bir güncellemenin etkili olması için sunucunun yeniden başlatılması gerekiyor (genellikle yeni çekirdek).";
    app_card: "Applications", "Uygulamalar";
    app_card_hint: "Puts a ready-to-use application on this empty site: files, database and administrator, with no setup wizard left open. Laravel and Symfony come as an empty project without accounts.",
        "Bu boş siteye kullanıma hazır bir uygulama kurar: dosyalar, veritabanı ve yönetici; açık kurulum sihirbazı kalmaz. Laravel ve Symfony hesapsız, boş proje olarak gelir.";
    app_choose: "Application", "Uygulama";
    app_title: "Site name", "Site adı";
    app_admin_user: "Administrator (Joomla, Drupal)", "Yönetici (Joomla, Drupal)";
    app_admin_email: "Administrator e-mail (Joomla, Drupal)", "Yönetici e-postası (Joomla, Drupal)";
    app_admin_password: "Administrator password", "Yönetici parolası";
    app_password_hint: "At least 12 characters. Leave empty to get a generated one, shown once.",
        "En az 12 karakter. Boş bırakırsan üretilir ve bir kez gösterilir.";
    app_password_once: "Administrator password, shown once", "Yönetici parolası, bir kez gösterilir";
    app_waiting: "The installation takes a few minutes. Keep this page open.",
        "Kurulum birkaç dakika sürer. Bu sayfayı açık tut.";
    app_install: "Install", "Kur";
    app_installed: "Installed:", "Kurulu uygulama:";
    app_open: "Open", "Aç";
    error_app: "The application could not be installed. The site must be empty and the daemon log says which step failed.",
        "Uygulama kurulamadı. Site boş olmalı; hangi adımın başarısız olduğu daemon günlüğünde yazıyor.";
    wp_card: "Install WordPress", "WordPress kur";
    wp_card_hint: "Downloads WordPress, makes its database and creates the first administrator. The password is shown once when you leave it empty.",
        "WordPress'i indirir, veritabanını açar ve ilk yöneticiyi oluşturur. Parolayı boş bırakırsan bir kez gösterilir.";
    wp_title: "Site title", "Site başlığı";
    wp_admin_user: "WordPress admin username", "WordPress yönetici adı";
    wp_admin_password: "WordPress admin password", "WordPress yönetici parolası";
    wp_admin_password_hint: "Leave empty to generate one.", "Boş bırakırsan üretilir.";
    wp_admin_email: "WordPress admin email", "WordPress yönetici e-postası";
    wp_multisite: "Multisite (subdirectory network)", "Çoklu site (alt dizin ağı)";
    wp_install: "Install WordPress", "WordPress'i kur";
    wp_installed: "WordPress is installed.", "WordPress kurulu.";
    wp_open_admin: "Open the WordPress admin", "WordPress yönetimini aç";
    wp_waiting: "Installing WordPress can take a minute. Do not close this page.",
        "WordPress kurulumu bir dakika sürebilir. Bu sayfayı kapatma.";
    wp_password_once: "WordPress admin password, shown once", "WordPress yönetici parolası, bir kez gösterilir";
    error_wordpress: "WordPress could not be installed. The task log has the step that failed.",
        "WordPress kurulamadı. Görev günlüğünde hangi adımın başarısız olduğu yazıyor.";
    error_wordpress_tls: "Get a certificate for the site first: one-click sign-in does not go over plain HTTP.",
        "Önce site için sertifika alın: tek tıkla giriş düz HTTP üzerinden yapılmaz.";
    php_version: "PHP version", "PHP sürümü";
    memory: "Memory limit (MB)", "Bellek sınırı (MB)";
    cpu: "CPU limit (%, 100 is one core)", "İşlemci sınırı (%, 100 bir çekirdek)";
    disk_limit: "Site disk limit (GB)", "Site disk sınırı (GB)";
    disk_limit_hint: "Limits files under this site's /home directory.",
        "Bu sitenin /home altındaki dosyalarını sınırlar.";
    monthly_transfer: "Monthly transfer limit (GB)", "Aylık aktarım sınırı (GB)";
    monthly_transfer_hint: "HTTP request and response bytes are measured every 15 seconds. Once the limit is observed, web requests return 509 until next month; in-flight requests may finish.",
        "HTTP istek ve yanıt baytları 15 saniyede bir ölçülür. Sınır görüldüğünde web istekleri sonraki aya kadar 509 yanıtı alır; sürmekte olanlar tamamlanabilir.";
    monthly_transfer_usage: "Collected this month (checked every 15 seconds):",
        "Bu ay toplanan (15 saniyede bir denetlenir):";
    resource_limits: "Site resource limits", "Site kaynak sınırları";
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
    suspension: "Suspension", "Askıya alma";
    suspension_hint: "A suspended site answers every visitor with \"503\" and its scheduled tasks stop. Files and databases stay as they are.", "Askıdaki site her ziyaretçiye \"503\" döner ve zamanlanmış görevleri durur. Dosyalar ve veritabanları olduğu gibi kalır.";
    suspend_site: "Suspend site", "Siteyi askıya al";
    resume_site: "Resume site", "Siteyi yeniden aç";
    cron_output: "Last output", "Son çıktı";
    cron_output_empty: "This task has not printed anything yet.", "Bu görev henüz bir şey yazmadı.";
    recovery_codes: "Recovery codes", "Kurtarma kodları";
    recovery_codes_hint: "If you lose your phone, each of these signs you in once in place of the app's code. Keep them somewhere safe; they are not shown again.", "Telefonunuzu kaybederseniz bunların her biri, uygulamadaki kod yerine bir kez giriş yapmanızı sağlar. Güvenli bir yerde saklayın; bir daha gösterilmez.";
    recovery_codes_saved: "I have saved them", "Kaydettim";
    passkeys: "Passkeys", "Passkey'ler";
    passkeys_link: "Sign in without a password: passkeys", "Parolasız giriş: passkey'ler";
    passkeys_hint: "A passkey signs you in with your fingerprint, face or PIN. It cannot be phished, and it stands for both the password and the code.", "Passkey ile parmak izi, yüz ya da PIN kullanarak girersiniz. Oltalamaya karşı korumalıdır; hem parolanın hem kodun yerini tutar.";
    passkeys_none: "No passkey yet.", "Henüz passkey yok.";
    passkeys_need_https: "Passkeys work when the panel is opened over HTTPS on its own domain (Admin → Instance → Panel access).", "Passkey'ler, panel kendi alan adıyla HTTPS üzerinden açıldığında çalışır (Admin → Instance → Panel access).";
    passkey_name: "Name, for example My laptop", "Ad, örneğin Dizüstüm";
    passkey_add: "Add a passkey", "Passkey ekle";
    passkey_sign_in: "Sign in with a passkey", "Passkey ile giriş yap";
    sign_in_as: "Sign in as", "Hesabına gir";
    support_title: "Support access", "Destek erişimi";
    support_link: "One-time support link", "Tek kullanımlık destek bağlantısı";
    support_link_ip: "Only from this address (optional)", "Yalnızca bu adresten (isteğe bağlı)";
    support_link_make: "Create link", "Bağlantı oluştur";
    support_link_hint: "Hand this over, after http:// or https:// as you open the panel. It works once, for one hour, and opens your account; what is done there is logged as support.", "Bunu, paneli nasıl açıyorsanız http:// ya da https:// ekleyerek iletin. Bir saat içinde bir kez çalışır ve sizin hesabınızı açar; yapılanlar destek adıyla kaydedilir.";
    support_enter_hint: "This link signs you in once, for one hour.", "Bu bağlantı bir saatliğine, bir kez giriş yaptırır.";
    egress: "Outgoing connections", "Dışarı giden bağlantılar";
    egress_open: "Allow all", "Hepsine izin ver";
    egress_watch: "Allow all, log unusual ports", "Hepsine izin ver, alışılmadık portları kaydet";
    egress_block: "Web and mail only", "Yalnızca web ve e-posta";
    egress_hint: "Web and mail means ports 53, 80, 443, 465 and 587. Refused and logged connections are in the system log as acp-egress.", "Web ve e-posta: 53, 80, 443, 465 ve 587 portları. Kaydedilen ve reddedilen bağlantılar sistem günlüğünde acp-egress adıyla görünür.";
    copy_site: "Copy this site", "Siteyi kopyala";
    copy_site_domain: "Domain of the copy", "Kopyanın alan adı";
    copy_site_hint: "A new site with the same files and databases, for staging or for moving to another domain. WordPress is pointed at its new database and address by itself; for other applications, set a database password and update the settings.", "Aynı dosya ve veritabanlarıyla yeni bir site: deneme ortamı ya da alan adı taşımak için. WordPress yeni veritabanına ve adresine kendiliğinden geçer; diğer uygulamalarda veritabanı parolası belirleyip ayarları güncelleyin.";
    redis_sessions: "Sessions", "Oturumlar";
    redis_sessions_hint: "A second Redis for sessions only: never evicted, saved once a minute.", "Yalnızca oturumlar için ikinci bir Redis: kayıt silmez, dakikada bir diske yazar.";
    page_cache: "Page cache", "Sayfa önbelleği";
    page_cache_intro: "The web server keeps finished pages for ten minutes and serves them without starting PHP. Signed-in visitors, carts and forms always go to PHP.", "Web sunucusu hazır sayfaları on dakika saklar ve PHP çalıştırmadan sunar. Oturum açmış ziyaretçiler, sepetler ve formlar her zaman PHP'ye gider.";
    addresses: "Addresses and maintenance", "Adresler ve bakım";
    www_off: "Leave www alone", "www'ye dokunma";
    redirect_domains: "Extra domains that lead here", "Buraya yönlenen ek alan adları";
    redirect_domains_hint: "Point their DNS at this server. Visitors are sent on to the site's own name; the certificate covers the site and www, so send other domains over plain HTTP or through Cloudflare.", "DNS kayıtlarını bu sunucuya yönlendirin. Ziyaretçiler sitenin kendi adına gönderilir; sertifika siteyi ve www'yi kapsar, diğer alan adları düz HTTP ya da Cloudflare üzerinden gelmeli.";
    maintenance_label: "Maintenance mode: visitors see \"down for maintenance\"", "Bakım modu: ziyaretçiler \"bakım çalışması var\" sayfasını görür";
    maintenance_on: "Maintenance", "Bakımda";
    delete_warning: "This permanently deletes the site, its files, databases and Linux user.",
        "Bu işlem siteyi, dosyalarını, veritabanlarını ve Linux kullanıcısını kalıcı olarak siler.";
    databases: "Databases", "Veritabanları";
    no_databases: "No databases yet.", "Henüz veritabanı yok.";
    database_engine: "Engine", "Motor";
    database_name: "Database name", "Veritabanı adı";
    database_name_hint: "Lowercase letters, digits and _. The site prefix is added for you.",
        "Küçük harf, rakam ve _. Site ön eki kendiliğinden eklenir.";
    create_database: "Create database", "Veritabanı oluştur";
    add_database: "Add database", "Veritabanı ekle";
    database_users: "Database users", "Veritabanı kullanıcıları";
    add_database_user: "Add database user", "Kullanıcı ekle";
    edit_database_user: "Edit database user", "Veritabanı kullanıcısını düzenle";
    db_permissions: "Permissions", "Yetkiler";
    db_read_write: "Read and write", "Okuma ve yazma";
    db_read_only: "Read only", "Yalnızca okuma";
    db_keep_password: "empty = unchanged", "boş = değişmez";
    db_generate_save: "Generate a new password and save", "Yeni parola üret ve kaydet";
    password_once: "Copy the password now. It is not shown again.",
        "Parolayı şimdi kopyalayın. Bir daha gösterilmeyecek.";
    host: "Host", "Sunucu";
    port: "Port", "Port";
    database_user: "User", "Kullanıcı";
    new_password: "New password", "Yeni parola";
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
    site_user_hint: "Linux user for this site, e.g. cayci. Letters, digits, _ and - only.",
        "Bu sitenin Linux kullanıcısı, örn. cayci. Harf, rakam, _ ve - kullanılabilir.";
    file_manager: "File Manager", "Dosya Yöneticisi";
    cron_jobs: "Cron Jobs", "Zamanlanmış Görevler";
    logs: "Logs", "Günlükler";
    domain_settings: "Domain settings", "Alan adı ayarları";
    root_directory: "Root directory", "Kök dizin";
    root_directory_hint: "The folder the web server serves. Empty serves the site\'s own folder.", "Web sunucusunun yayınladığı klasör. Boş bırakılırsa sitenin kendi klasörü yayınlanır.";
    sftp_command: "Command", "Komut";
    php_settings: "PHP settings", "PHP ayarları";
    php_server_settings: "Server-wide PHP configuration", "Sunucu geneli PHP yapılandırması";
    php_ini_untouched: "The distribution's php.ini is never changed. Custom values live in a separate ACpalius override for this PHP version.", "Dağıtımın php.ini dosyası değiştirilmez. Özel değerler bu PHP sürümüne ait ayrı bir ACpalius dosyasında tutulur.";
    php_ini_editor_hint: "Use one directive = value per line. Only the directives listed below are accepted, without comments.", "Her satıra bir yönerge = değer yazın. Yalnızca aşağıda listelenen yönergeler kabul edilir; yorum satırı yazılmaz.";
    php_supported_directives: "Accepted directives", "Kabul edilen yönergeler";
    php_custom_active: "Custom override active", "Özel ayar etkin";
    php_default_active: "Package defaults active", "Paket varsayılanları etkin";
    php_save_custom: "Save custom PHP settings", "Özel PHP ayarlarını kaydet";
    php_reset_custom: "Reset to package defaults", "Paket varsayılanlarına dön";
    php_reset_confirm: "This removes the ACpalius override for this version and restarts its active site PHP-FPM services.", "Bu sürümün ACpalius özel ayar dosyasını kaldırır ve etkin site PHP-FPM servislerini yeniden başlatır.";
    php_extensions_hint: "Every module of this version is listed. Switching one restarts the PHP-FPM service of the sites that use this version. If PHP rejects the change, it is undone.", "Bu sürümün tüm modülleri listelenir. Birini değiştirmek, bu sürümü kullanan sitelerin PHP-FPM servisini yeniden başlatır. PHP değişikliği reddederse geri alınır.";
    php_extension_enabled: "Enabled", "Etkin";
    php_extension_disabled: "Disabled", "Kapalı";
    php_enable: "Enable", "Aç";
    php_disable: "Disable", "Kapat";
    php_configuration_unavailable: "PHP configuration could not be read. The daemon may be unavailable or the selected version may not be installed.", "PHP yapılandırması okunamadı. Daemon yanıt vermiyor veya seçilen sürüm kurulu olmayabilir.";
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
    cron_count: "Tasks", "Görev";
    cron_status_missing: "Run status unavailable", "Çalışma durumu alınamadı";
    cron_command: "Command", "Komut";
    cron_schedule: "Schedule", "Zamanlama";
    cron_last_run: "Last run", "Son çalışma";
    cron_next_run: "Next run", "Sonraki çalışma";
    cron_mode: "Form", "Form";
    cron_mode_simple: "Simple", "Basit";
    cron_mode_advanced: "Detailed", "Gelişmiş";
    cron_line_hint: "Paste the command as your application or guide gives it, one per line: a PHP script, or a curl / wget request. A schedule at the start of a line (*/5 * * * *) is used instead of the one above. PHP runs with this site's PHP version.", "Komutu uygulamanızın ya da rehberin verdiği gibi yapıştırın, her satıra bir tane: bir PHP betiği veya curl / wget isteği. Satır başında zamanlama (*/5 * * * *) varsa yukarıdaki yerine o kullanılır. PHP, bu sitenin PHP sürümüyle çalışır.";
    cron_line: "Line {}", "{}. satır";
    optional_services: "Optional services", "İsteğe bağlı servisler";
    optional_services_hint: "These are not installed with the panel, so an idle server spends nothing on them. Installing takes a few minutes and restarts the panel at the end; sites keep running, their PHP restarts once when PostgreSQL is added.", "Bunlar panelle birlikte kurulmaz; böylece boşta duran sunucu onlara kaynak harcamaz. Kurulum birkaç dakika sürer ve sonunda panel yeniden başlar; siteler çalışmaya devam eder, PostgreSQL eklenirken PHP'leri bir kez yeniden başlar.";
    optional_install: "Install", "Kur";
    cron_kind_http: "Web request", "Web isteği";
    cron_kind_php: "PHP script", "PHP betiği";
    cron_kind_laravel: "Laravel schedule:run", "Laravel schedule:run";
    cron_kind_symfony: "Symfony console command", "Symfony konsol komutu";
    cron_paused: "Paused", "Duraklatıldı";
    cron_running: "Running", "Çalışıyor";
    cron_ok: "Succeeded", "Başarılı";
    cron_failed: "Failed", "Başarısız";
    cron_never: "Not run yet", "Henüz çalışmadı";
    cron_exit_code: "Exit code", "Çıkış kodu";
    cron_run_queued: "Start requested", "Başlatma istendi";
    cron_run_now: "Run now", "Şimdi çalıştır";
    cron_pause: "Pause", "Duraklat";
    cron_resume: "Resume", "Sürdür";
    cron_delete_confirm: "Remove this scheduled task?", "Bu zamanlanmış görev silinsin mi?";
    cron_none: "No scheduled tasks yet.", "Henüz zamanlanmış görev yok.";
    cron_new: "New scheduled task", "Yeni zamanlanmış görev";
    cron_intro: "Tasks run as this site's own user, in the same cage as its PHP, and stop after 5 minutes. A task is a PHP script, a framework command or a web request; other shell commands are not run.", "Görevler bu sitenin kendi kullanıcısıyla, PHP'siyle aynı kafeste çalışır ve 5 dakikada durdurulur. Görev bir PHP betiği, çatı komutu veya web isteği olabilir; başka kabuk komutu çalıştırılmaz.";
    cron_kind: "Task type", "Görev türü";
    cron_script: "Script (for a PHP script)", "Betik (PHP betiği için)";
    cron_script_hint: "A .php file (or artisan / console) inside the project folder, written relative to it, such as cron/run.php.", "Proje klasörünün içindeki bir .php dosyası (ya da artisan / console), ona göre yazılır; örneğin cron/run.php.";
    cron_console: "Console command", "Konsol komutu";
    cron_console_hint: "An app: command or one of the standard ones, such as messenger:consume.", "Bir app: komutu veya messenger:consume gibi standart komutlardan biri.";
    cron_args: "Arguments", "Argümanlar";
    cron_args_hint: "Separated by blanks. Letters, digits and . _ : / = @ , + - only; no quotes, variables or shell characters.", "Boşlukla ayrılır. Yalnızca harf, rakam ve . _ : / = @ , + -; tırnak, değişken veya kabuk karakteri yok.";
    cron_preset: "Schedule", "Zamanlama";
    cron_every_minute: "Every minute", "Her dakika";
    cron_every_5: "Every 5 minutes", "Her 5 dakika";
    cron_hourly: "Hourly", "Saatlik";
    cron_daily: "Daily", "Günlük";
    cron_weekly: "Weekly", "Haftalık";
    cron_custom: "Custom expression", "Özel ifade";
    cron_expression: "Cron expression (used for Custom)", "Cron ifadesi (Özel için)";
    cron_expression_hint: "Five fields: minute hour day month weekday. Lists, ranges and steps work; day and weekday cannot both be set. Times are in the server's time zone.", "Beş alan: dakika saat gün ay haftanın günü. Liste, aralık ve adım kullanılabilir; gün ile haftanın günü birlikte verilemez. Saatler sunucunun saat dilimindedir.";
    cron_add: "Add task", "Görev ekle";
    bk_title: "Backups", "Yedekler";
    bk_intro: "Backups are encrypted and stored in a restic repository per site. After the first one, each backup only stores what changed.", "Yedekler şifrelenir ve her site için bir restic deposunda tutulur. İlkinden sonra her yedek yalnızca değişeni saklar.";
    bk_server_intro: "Choose where backups go and when scheduled backups may run. Below, set which sites are backed up automatically.", "Yedeklerin nereye gideceğini ve zamanlanmış yedeklerin ne zaman çalışabileceğini seçin. Hangi sitelerin otomatik yedekleneceğini aşağıdan ayarlayın.";
    bk_schedule_intro: "Only an administrator sets these. Site users can still take, download and restore backups by hand.", "Bunları yalnızca yönetici ayarlar. Site kullanıcıları yine elle yedek alabilir, indirebilir ve geri yükleyebilir.";
    bk_schedule_off: "Off", "Kapalı";
    bk_no_sites: "There are no sites yet.", "Henüz site yok.";
    bk_window_hint: "Scheduled backups only start between these hours (server time), so they stay out of the way of your visitors. Equal hours mean any time.", "Zamanlanmış yedekler yalnızca bu saatler arasında (sunucu saati) başlar; ziyaretçileri yormaz. Eşit saatler her zaman demektir.";
    bk_from: "From (hour)", "Başlangıç (saat)";
    bk_to: "Until (hour)", "Bitiş (saat)";
    bk_max_keep: "Most backups a site may keep per place", "Bir sitenin her yerde tutabileceği en çok yedek";
    bk_max_keep_hint: "When a site goes over its limit, the oldest backup is removed.", "Bir site sınırı aşınca en eski yedek silinir.";
    bk_place_local: "This server (a folder)", "Bu sunucu (bir klasör)";
    bk_place_s3: "AWS S3", "AWS S3";
    bk_place_r2: "Cloudflare R2", "Cloudflare R2";
    bk_place_on: "Use this place", "Bu yeri kullan";
    bk_local_dir: "Folder", "Klasör";
    bk_local_hint: "An absolute path outside the system folders, for example /var/backups/acpalius. A different disk is better than the one the sites live on.", "Sistem klasörlerinin dışında mutlak bir yol, örn. /var/backups/acpalius. Sitelerin durduğu diskten farklı bir disk daha iyidir.";
    bk_region: "Region", "Bölge";
    bk_bucket: "Bucket", "Kova (bucket)";
    bk_prefix: "Folder inside the bucket (optional)", "Kova içindeki klasör (isteğe bağlı)";
    bk_key_id: "Access key ID", "Erişim anahtarı kimliği";
    bk_secret: "Secret access key", "Gizli erişim anahtarı";
    bk_secret_saved: "A key is saved. Leave empty to keep it.", "Bir anahtar kayıtlı. Korumak için boş bırakın.";
    bk_secret_hint: "Stored encrypted. It is never shown again.", "Şifrelenerek saklanır. Bir daha gösterilmez.";
    bk_account: "Account ID", "Hesap kimliği";
    bk_test: "Test this place", "Bu yeri dene";
    bk_save: "Save backup settings", "Yedek ayarlarını kaydet";
    bk_key_note: "Backups are encrypted with a key worked out from /etc/acpalius/secret.key. Keep a copy of that file somewhere else: without it the backups cannot be opened.", "Yedekler, /etc/acpalius/secret.key dosyasından türetilen bir anahtarla şifrelenir. Bu dosyanın bir kopyasını başka bir yerde saklayın: o olmadan yedekler açılamaz.";
    bk_remote_note: "Deleting a site does not delete its backups from AWS S3 or Cloudflare R2; remove them there if you no longer need them.", "Bir siteyi silmek yedeklerini AWS S3 veya Cloudflare R2'den silmez; gerekmiyorsa oralardan kaldırın.";
    bk_no_place: "The administrator has not switched on a place for backups yet.", "Yönetici henüz yedekler için bir yer açmadı.";
    bk_now: "Back up now", "Şimdi yedekle";
    bk_what: "What to back up", "Neyi yedekle";
    bk_where: "Where", "Nereye";
    bk_scope_all: "Files and databases", "Dosyalar ve veritabanları";
    bk_scope_files: "Files only", "Yalnızca dosyalar";
    bk_scope_databases: "Databases only", "Yalnızca veritabanları";
    bk_start: "Start backup", "Yedeklemeyi başlat";
    bk_schedule: "Automatic backups", "Otomatik yedekler";
    bk_schedule_on: "Back up automatically", "Otomatik yedekle";
    bk_frequency: "How often", "Ne sıklıkla";
    bk_daily: "Every day", "Her gün";
    bk_weekly: "Every week", "Her hafta";
    bk_monthly: "Every month", "Her ay";
    bk_weekday: "Day of the week", "Haftanın günü";
    bk_weekday_names: "Monday,Tuesday,Wednesday,Thursday,Friday,Saturday,Sunday", "Pazartesi,Salı,Çarşamba,Perşembe,Cuma,Cumartesi,Pazar";
    bk_keep: "Backups to keep per place", "Her yerde tutulacak yedek sayısı";
    bk_places: "Places", "Yerler";
    bk_save_schedule: "Save schedule", "Zamanlamayı kaydet";
    bk_list: "Your backups", "Yedekleriniz";
    bk_none: "No backups yet.", "Henüz yedek yok.";
    bk_when: "Date", "Tarih";
    bk_size: "Size", "Boyut";
    bk_origin: "Origin", "Kaynak";
    bk_origin_manual: "By hand", "Elle";
    bk_origin_scheduled: "Scheduled", "Zamanlanmış";
    bk_origin_safety: "Before a restore", "Geri yüklemeden önce";
    bk_restore: "Restore", "Geri yükle";
    bk_restore_confirm: "Restore this backup? The site goes back to how it was then. A safety backup of the present state is made first.", "Bu yedek geri yüklensin mi? Site o günkü haline döner. Önce şimdiki halin bir güvenlik yedeği alınır.";
    bk_delete_confirm: "Delete this backup for good?", "Bu yedek kalıcı olarak silinsin mi?";
    bk_download: "Download", "İndir";
    bk_prepare: "Prepare download", "İndirmeyi hazırla";
    bk_download_note: "A prepared download is kept for one hour.", "Hazırlanan indirme bir saat saklanır.";
    bk_part_files: "Files", "Dosyalar";
    bk_tasks: "Recent activity", "Son işlemler";
    bk_task_backup: "Backup", "Yedekleme";
    bk_task_restore: "Restore", "Geri yükleme";
    bk_task_delete: "Delete", "Silme";
    bk_task_download: "Download", "İndirme";
    bk_waiting: "Waiting", "Sırada";
    bk_running: "Running", "Çalışıyor";
    bk_done: "Done", "Bitti";
    bk_failed: "Failed", "Başarısız";
    bk_queued: "Added to the queue. It runs in the background; this page updates by itself.", "Kuyruğa eklendi. Arka planda çalışır; bu sayfa kendiliğinden güncellenir.";
    bk_disk_note: "Backups wait while the server's disk is almost full.", "Sunucunun diski neredeyse doluyken yedekler beklemeye alınır.";
    bk_total: "Backups kept", "Tutulan yedek";
    error_php_busy: "Another PHP installation or removal is still running. Wait for it to finish.", "Başka bir PHP kurulumu veya kaldırması hâlâ sürüyor. Bitmesini bekleyin.";
    error_php_in_use: "Sites still use that PHP version. Move them to another version first.", "Siteler hâlâ bu PHP sürümünü kullanıyor. Önce onları başka bir sürüme taşıyın.";
    php_versions_title: "PHP versions", "PHP sürümleri";
    php_versions_hint: "Install any PHP version from 7.0 to 8.5, switch it off when it is not needed, or remove it. A site can use any version that is installed and on. Every version comes with the ionCube Loader, switched off.", "7.0 ile 8.5 arasındaki her PHP sürümünü kurabilir, gerekmediğinde kapatabilir veya kaldırabilirsiniz. Bir site kurulu ve açık her sürümü kullanabilir. Her sürüm ionCube Loader ile gelir, kapalıdır.";
    php_state_missing: "Not installed", "Kurulu değil";
    php_state_on: "On", "Açık";
    php_state_off: "Off", "Kapalı";
    php_eol: "No security fixes", "Güvenlik güncellemesi yok";
    php_eol_hint: "This version no longer gets security fixes from PHP. Use it only as long as you must.", "Bu sürüme PHP artık güvenlik güncellemesi vermiyor. Yalnızca gerektiği kadar kullanın.";
    php_install: "Install", "Kur";
    php_remove: "Remove", "Kaldır";
    php_remove_confirm: "Remove this PHP version and its packages from the server? Sites do not use it.", "Bu PHP sürümü ve paketleri sunucudan kaldırılsın mı? Hiçbir site kullanmıyor.";
    php_switch_on: "Switch on", "Aç";
    php_switch_off: "Switch off", "Kapat";
    php_sites_using: "Sites", "Siteler";
    php_tasks: "Recent installations and removals", "Son kurulumlar ve kaldırmalar";
    php_task_install: "Installing", "Kuruluyor";
    php_task_remove: "Removing", "Kaldırılıyor";
    php_ioncube_hint: "Off by default. Switch it on only for a site that needs encoded files.", "Varsayılan olarak kapalı. Yalnızca kodlanmış dosya kullanan bir site için açın.";
    php_modules_none: "No modules were found for this version.", "Bu sürüm için modül bulunamadı.";
    error_backup_limit: "Too many backup tasks are waiting. Wait for them to finish.", "Çok fazla yedek işlemi bekliyor. Bitmelerini bekleyin.";
    error_backup_place: "That place is not switched on.", "Bu yer açık değil.";
    error_backup_secret: "Give the secret access key to switch that place on.", "Bu yeri açmak için gizli erişim anahtarını girin.";
    error_backup_range: "The hours or numbers are out of range.", "Saatler veya sayılar aralığın dışında.";
    error_backup_gone: "That backup no longer exists.", "Bu yedek artık yok.";
    measure_now: "Measure now", "Şimdi ölç";
    total_sites: "Sites", "Site";
    total_users: "Users", "Kullanıcı";
    total_subdomains: "Subdomains", "Alt alan adı";
    auto_updates: "Automatic security updates", "Otomatik güvenlik güncellemeleri";
    auto_updates_hint: "Ubuntu installs its security fixes on its own. To switch this off, set the value to 0 in", "Ubuntu güvenlik düzeltmelerini kendiliğinden kurar. Kapatmak için şu dosyada değeri 0 yapın:";
    php_presets: "Ready-made profiles", "Hazır profiller";
    php_presets_hint: "Writes these settings for the selected version. Your other overrides stay; change any value afterwards in the fields below.", "Seçili sürüm için bu ayarları yazar. Diğer geçersiz kılmalarınız kalır; sonradan aşağıdaki alanlardan istediğiniz değeri değiştirebilirsiniz.";
    php_preset_security: "Maximum security", "Maksimum güvenlik";
    php_preset_security_hint: "Switches off command functions, remote URL opening and cookies over plain HTTP. Some sites and plugins stop working.", "Komut fonksiyonlarını, uzak URL açmayı ve düz HTTP çerezlerini kapatır. Bazı siteler ve eklentiler çalışmaz.";
    php_preset_balanced: "Balanced", "Dengeli";
    php_preset_balanced_hint: "Sensible values that suit almost every site.", "Hemen her siteye uyan değerler.";
    php_preset_performance: "Maximum performance", "Maksimum performans";
    php_preset_performance_hint: "A larger OPcache with JIT; code changes show within 60 seconds.", "JIT ile daha büyük OPcache; kod değişikliği en geç 60 saniyede görünür.";
    php_modules_of: "Modules", "Modüller";
    firewall_confirm: "Keep this change", "Bu değişikliği koru";
    firewall_confirm_hint: "Still reaching the panel? Confirm within a minute, or the previous firewall settings come back.", "Panele hâlâ ulaşabiliyor musunuz? Bir dakika içinde onaylayın, yoksa önceki güvenlik duvarı ayarları geri gelir.";
    export_csv: "Export as CSV", "CSV olarak indir";
    wp_login_now: "Sign in to WordPress", "WordPress'e giriş yap";
    wp_update: "Back up and update", "Yedekle ve güncelle";
    wp_update_hint: "Saves the database to tmp/wp-before-update.sql, then updates WordPress, plugins and themes.", "Veritabanını tmp/wp-before-update.sql dosyasına kaydeder, sonra WordPress'i, eklentileri ve temaları günceller.";
    wp_updated: "Updated. The database from before is in tmp/wp-before-update.sql.", "Güncellendi. Önceki veritabanı tmp/wp-before-update.sql dosyasında.";
    wp_login_hint: "One click, no password: a link that works once, for five minutes.", "Tek tık, parola yok: beş dakika geçerli, tek kullanımlık bağlantı.";
    ntfy_topic: "your-secret-topic", "gizli-konu-adiniz";
    permissions_reset: "Reset file permissions", "Dosya izinlerini sıfırla";
    permissions_reset_hint: "Gives every file in the project folder back to the site's account and sets folders to 755 and files to 644. Use it when uploads fail or the site shows permission errors.", "Proje klasöründeki her dosyayı sitenin hesabına geri verir; klasörleri 755, dosyaları 644 yapar. Yükleme başarısız olduğunda ya da site izin hatası verdiğinde kullanın.";
    health_title: "Server setup", "Sunucu kurulumu";
    server_health: "Server health", "Sunucu sağlığı";
    srv_info: "Server information", "Sunucu bilgileri";
    srv_hostname: "Hostname", "Sunucu adı (hostname)";
    srv_ip: "IP address", "IP adresi";
    srv_nameserver: "Nameserver", "Ad sunucusu";
    srv_os: "Operating system", "İşletim sistemi";
    srv_arch: "Architecture", "Mimari";
    srv_type: "Server type", "Sunucu türü";
    srv_production: "Production", "Üretim";
    srv_staging: "Test (staging certificates)", "Test (deneme sertifikaları)";
    srv_accounts: "Hosting accounts", "Barındırma hesabı";
    srv_cpu_info: "Processor information", "İşlemci bilgileri";
    srv_cpu_cores: "CPU cores", "Çekirdek sayısı";
    srv_cpu_vendor: "Vendor", "Üretici";
    srv_cpu_model: "Model", "Model";
    srv_cpu_speed: "Speed", "Hız";
    srv_cpu_cache: "Cache", "Önbellek";
    srv_storage: "Storage and memory", "Depolama ve bellek";
    srv_memory_total: "Total memory", "Toplam bellek";
    srv_memory_free: "Free memory", "Boş bellek";
    srv_disk_used: "Disk used", "Kullanılan disk";
    srv_disk_usage: "Disk usage", "Disk doluluğu";
    reputation: "IP reputation", "IP itibarı";
    reputation_for: "IP reputation for", "İtibarı sorgulanan IP";
    reputation_check: "Force an IP reputation check", "IP itibarını şimdi denetle";
    reputation_hint: "The button asks the blocklists from this server. Click a name to see its own page about this address.", "Düğme kara listeleri bu sunucudan sorgular. Bir sağlayıcının bu adresle ilgili sayfasını görmek için adına tıklayın.";
    reputation_clean: "Not listed", "Listede değil";
    reputation_listed: "Listed", "Kara listede";
    reputation_unknown: "Did not answer, check by hand", "Yanıt vermedi, elle bakın";
    reputation_closed: "Service closed in 2024", "Hizmet 2024'te kapandı";
    reputation_private: "This server has no public IPv4 address to check.", "Bu sunucunun denetlenecek herkese açık bir IPv4 adresi yok.";
    see_all: "See all", "Hepsini gör";
    health_intro: "The server is scanned for settings that are wrong or missing. Do the open items to reach 100%.",
        "Sunucu, hatalı veya eksik ayarlar için taranır. %100'e ulaşmak için açık maddeleri tamamlayın.";
    health_scan: "Scan again", "Yeniden tara";
    health_fix_swap: "Create swap", "Takas alanı oluştur";
    health_fix_quota: "Turn on disk quotas", "Disk kotalarını aç";
    health_fix_swap_confirm: "Create a swap file of the chosen size on the disk? It is kept after restarts.", "Seçilen boyutta bir takas dosyası diskte oluşturulsun mu? Yeniden başlatmalarda korunur.";
    health_fix_quota_confirm: "Add usrquota to the disk of the sites in /etc/fstab, install the quota tools and remount it? The sites keep running.", "Sitelerin diski için /etc/fstab dosyasına usrquota eklenip kota araçları kurulsun ve disk yeniden bağlansın mı? Siteler çalışmaya devam eder.";
    error_fix_exists: "Nothing was changed: that is set up already, or there is no room for it.", "Hiçbir şey değişmedi: bu zaten kurulu ya da bunun için yer yok.";
    error_fix_fstab: "Nothing was changed: the disk that holds the sites is not listed in /etc/fstab (or could not be found), so the option cannot be kept after a restart. Add its line to /etc/fstab first.", "Hiçbir şey değişmedi: sitelerin bulunduğu disk /etc/fstab içinde yok (veya bulunamadı); seçenek yeniden başlatmadan sonra korunamaz. Önce satırını /etc/fstab'a ekleyin.";
    error_fix_unsupported: "Nothing was changed: this disk needs the option set when it is mounted at boot. Add usrquota to its line in /etc/fstab and restart the server.", "Hiçbir şey değişmedi: bu diskte seçenek açılışta bağlanırken verilmelidir. /etc/fstab içindeki satırına usrquota ekleyip sunucuyu yeniden başlatın.";
    health_done: "Done", "Tamam";
    health_todo: "To do", "Yapılacak";
    health_area_security: "Security", "Güvenlik";
    health_area_backups: "Backups", "Yedekleme";
    health_area_alerts: "Notifications", "Bildirimler";
    health_area_sites: "Sites", "Siteler";
    health_area_updates: "Updates", "Güncellemeler";
    health_area_server: "Server", "Sunucu";
    health_passed: "checks passed", "kontrol sorunsuz";
    health_admins_two_factor: "Every administrator should use two-factor login.",
        "Her yönetici iki adımlı doğrulama kullanmalı.";
    health_db_manager: "The database manager is on while the panel has no domain with HTTPS.",
        "Panelin HTTPS'li bir alan adı yokken veritabanı yöneticisi açık.";
    health_malware: "Turn on the nightly malware scan.",
        "Gece zararlı yazılım taramasını açın.";
    health_hostname: "Give the server a real hostname, such as server.example.com.",
        "Sunucuya server.example.com gibi gerçek bir sunucu adı verin.";
    health_disk_full: "The disk is almost full; clean up or add space.",
        "Disk neredeyse dolu; temizlik yapın veya yer ekleyin.";
    health_swap: "The server has no swap; a memory spike can kill services.",
        "Sunucuda takas alanı (swap) yok; bellek ani yükselirse servisler kapanabilir.";
    health_root_login: "Do not let the server's root login sign in to the panel.",
        "Sunucunun root girişinin panele girmesine izin vermeyin.";
    health_acme_staging: "Let's Encrypt is in test mode; browsers do not trust those certificates.",
        "Let's Encrypt test modunda; tarayıcılar bu sertifikalara güvenmez.";
    health_panel_update: "A newer version of the panel is available.",
        "Panelin daha yeni bir sürümü var.";
    health_no_https: "Some sites have no HTTPS certificate.",
        "Bazı sitelerin HTTPS sertifikası yok.";
    health_old_php: "Some sites run a PHP version that no longer gets security fixes.",
        "Bazı siteler artık güvenlik yaması almayan bir PHP sürümünde çalışıyor.";
    health_quotas: "The disk limits of the sites are not enforced: /home needs usrquota.",
        "Sitelerin disk sınırları uygulanmıyor: /home için usrquota gerekli.";
    health_scan_failed: "The last nightly malware scan failed.", "Son gece kötü amaçlı yazılım taraması başarısız oldu.";
    health_reboot: "The server has to restart to finish an update.", "Sunucunun bir güncellemeyi bitirmek için yeniden başlaması gerekiyor.";
    health_php_updates: "PHP updates are waiting.", "PHP güncellemeleri bekliyor.";
    health_package_updates: "Updates for Ubuntu and server packages are waiting.", "Ubuntu ve sunucu paketleri için güncellemeler bekliyor.";
    tool_health_text: "Scan the server for wrong or missing settings, and see what to do about each one. The score on the dashboard comes from here.",
        "Sunucuyu hatalı veya eksik ayarlar için tarayın ve her biri için ne yapılacağını görün. Dashboard'daki skor buradan gelir.";
    tool_isolation_text: "Decide what every site may take from the server: memory, processors, disk, files, database use. Sites share profiles, so a hundred sites are one decision.",
        "Her sitenin sunucudan ne kadar alabileceğine karar verin: bellek, işlemci, disk, dosya, veritabanı kullanımı. Siteler profilleri paylaşır; yüz site tek bir karardır.";
    iso_title: "Isolation", "İzolasyon";
    iso_profiles: "Profiles", "Profiller";
    iso_sites: "Sites", "Siteler";
    iso_accounts: "Accounts", "Hesaplar";
    iso_server: "Server", "Sunucu";
    iso_add_profile: "Add profile", "Profil ekle";
    iso_edit: "Edit", "Düzenle";
    iso_delete: "Delete", "Sil";
    iso_delete_confirm: "Delete this profile?", "Bu profil silinsin mi?";
    iso_name: "Name", "Ad";
    iso_memory: "Memory (MB)", "Bellek (MB)";
    iso_cpu: "Processor (%)", "İşlemci (%)";
    iso_disk: "Disk (GB)", "Disk (GB)";
    iso_transfer: "Transfer (GB a month)", "Aktarım (GB / ay)";
    iso_tasks: "Processes", "Süreçler";
    iso_io_weight: "Disk share", "Disk payı";
    iso_io_read: "Disk read (MB/s)", "Disk okuma (MB/sn)";
    iso_io_write: "Disk write (MB/s)", "Disk yazma (MB/sn)";
    iso_inodes: "Files", "Dosyalar";
    iso_workers: "PHP workers", "PHP işçileri";
    iso_db_conn: "Database connections", "Veritabanı bağlantıları";
    iso_db_queries: "Queries an hour", "Saatlik sorgu";
    iso_none: "no limit", "sınırsız";
    iso_auto: "automatic", "otomatik";
    iso_apply: "Apply to the sites that follow it now", "Onu izleyen sitelere şimdi uygula";
    iso_follow: "Follows", "İzlediği profil";
    iso_custom: "Own limits", "Kendi sınırları";
    iso_behind: "behind its profile", "profilinin gerisinde";
    iso_followers: "sites", "site";
    iso_users: "accounts", "hesap";
    iso_budget_memory: "Memory budget (MB)", "Bellek bütçesi (MB)";
    iso_budget_disk: "Disk budget (GB)", "Disk bütçesi (GB)";
    iso_default_profile: "New sites start with", "Yeni siteler şununla başlar";
    iso_used: "in use", "kullanımda";
    iso_hit_memory: "memory ceiling", "bellek sınırı";
    iso_hit_oom: "killed for memory", "bellek yüzünden kapatıldı";
    iso_hit_cpu: "processor held back", "işlemci kısıldı";
    iso_hit_tasks: "process limit", "süreç sınırı";
    iso_calm: "no limit reached", "sınıra ulaşılmadı";
    iso_in_last: "in the last", "son";
    iso_hours: "hours", "saatte";
    iso_minutes: "minutes", "dakikada";
    iso_total_since: "in total since the service started", "servis başladığından beri toplam";
    iso_cpu_hint: "Held back often. A bigger profile would give this site more processor.",
        "Sık kısılıyor. Bir üst profil bu siteye daha fazla işlemci verir.";
    iso_quota_off: "Disk limits are not enforced on this server: the disk of the sites has no quota support, so a site can grow past the disk limit shown here.",
        "Bu sunucuda disk sınırları uygulanmıyor: sitelerin diskinde kota desteği yok, bu yüzden bir site burada görünen disk sınırını aşabilir.";
    iso_quota_off_short: "not enforced", "uygulanmıyor";
    iso_since: "The recent figure covers the last day at most, or the time since the background service started watching. The total counts since the site's service last started. One count is one 100 ms period in which the processor was held back.", "Yakın tarihli sayı en çok son bir günü ya da arka plan servisinin izlemeye başladığından beri geçen süreyi kapsar. Toplam, sitenin servisi en son başladığından beri sayar. Bir sayı, işlemcinin tutulduğu 100 ms'lik bir dönemdir.";
    iso_promised: "Memory promised to sites", "Sitelere söz verilen bellek";
    iso_of_ram: "of the server's memory", "sunucunun belleğinden";
    iso_over: "More is promised than the server has. That works while sites do not all ask at once.",
        "Sunucuda olandan fazlası söz verilmiş. Siteler aynı anda istemedikçe bu çalışır.";
    iso_no_answer: "The background service does not answer, so there are no numbers.",
        "Arka plan servisi yanıt vermiyor, bu yüzden sayı yok.";
    iso_help_title: "How isolation works", "İzolasyon nasıl çalışır";
    iso_help_intro: "Every site runs in its own cage: its own account, its own PHP service and a share of the server that it cannot go over. A profile is a named set of those limits. Give a site a profile and it takes the limits; change the profile and, when you say so, the sites that follow it change with it.",
        "Her site kendi kafesinde çalışır: kendi hesabı, kendi PHP servisi ve aşamayacağı bir sunucu payı. Profil, bu sınırların adlandırılmış bir kümesidir. Bir siteye profil verirseniz sınırları alır; profili değiştirip isterseniz onu izleyen siteler de değişir.";
    iso_help_limits: "Memory and processor are for everything the site runs, PHP and scheduled tasks together. Processes are the most it may start at once. The disk share matters when sites compete for the disk; speeds put a ceiling on it. Files is the number of files and folders the account may own. PHP workers are how many requests PHP answers at once; automatic follows the memory. Database limits count connections and queries an hour per database user; PostgreSQL counts connections only. Empty means no limit.",
        "Bellek ve işlemci, sitenin çalıştırdığı her şey içindir: PHP ve zamanlanmış görevler birlikte. Süreçler, aynı anda başlatabileceği en fazla sayıdır. Siteler diski çekiştiğinde disk payı belirleyicidir; hızlar tavan koyar. Dosyalar, hesabın sahip olabileceği dosya ve klasör sayısıdır. PHP işçileri, PHP'nin aynı anda yanıtladığı istek sayısıdır; otomatik, belleği izler. Veritabanı sınırları, veritabanı kullanıcısı başına bağlantıyı ve saatlik sorguyu sayar; PostgreSQL yalnızca bağlantıyı sayar. Boş bırakmak sınır yok demektir.";
    iso_help_accounts: "A budget is the most all the sites of one account may add up to. It stops a site manager from using a bigger profile than they were given room for. Administrators have none.",
        "Bütçe, bir hesabın tüm sitelerinin toplayabileceği en fazla değerdir. Bir site yöneticisinin payından büyük bir profil kullanmasını engeller. Yöneticilerin bütçesi yoktur.";
    iso_help_pressure: "These counters come from the kernel and only grow while the site's service runs. A site that often reaches a ceiling needs a bigger profile, or has a problem.",
        "Bu sayaçlar çekirdekten gelir ve yalnızca sitenin servisi çalışırken artar. Sık sık bir sınıra ulaşan site daha büyük bir profile ihtiyaç duyar ya da sorunludur.";
    iso_saved: "Saved. The sites are being updated.", "Kaydedildi. Siteler güncelleniyor.";
    iso_owner_default: "The account's own profile", "Hesabın kendi profili";
    wizard_title: "Welcome: set the server up", "Hoş geldiniz: sunucuyu hazırlayın";
    wizard_intro: "These are the settings we recommend for a server that is safe to leave running. Open any of them to set it up.",
        "Sorunsuz ve güvenli çalışması için önerdiğimiz ayarlar bunlar. Ayarlamak için birini açın.";
    wizard_dismiss: "Do not show again", "Bir daha gösterme";
    wizard_details: "All checks", "Tüm denetimler";
    wizard_later: "Later", "Sonra";
    advice_two_factor: "Turn on two-factor login for your account.", "Hesabınızda iki adımlı doğrulamayı açın.";
    advice_panel_domain: "Give the panel a domain, so that it is reached over HTTPS.", "Panele bir alan adı verin; böylece HTTPS ile açılır.";
    advice_firewall: "Turn the firewall on.", "Güvenlik duvarını açın.";
    advice_first_site: "Create your first site.", "İlk sitenizi oluşturun.";
    advice_backups: "Some sites are not backed up automatically.", "Bazı siteler otomatik yedeklenmiyor.";
    advice_offsite: "Backups stay on this server only; add S3 or R2.", "Yedekler yalnızca bu sunucuda duruyor; S3 ya da R2 ekleyin.";
    advice_notify: "Add a notification channel, to hear when something goes wrong.", "Bir şeyler ters gittiğinde haberiniz olsun diye bildirim kanalı ekleyin.";
    panel_update: "Update", "Güncelleme";
    installed_version: "Installed version", "Kurulu sürüm";
    check_for_update: "Check for a new version", "Yeni sürüm var mı bak";
    update_available: "New version", "Yeni sürüm";
    up_to_date: "Up to date", "Güncel";
    update_now: "Update now", "Şimdi güncelle";
    update_restarts: "The page follows along by itself. The panel restarts near the end and may not answer for a moment.", "Sayfa kendiliğinden yenilenir. Sona doğru panel yeniden başlar ve kısa süre yanıt vermeyebilir.";
    update_done: "Update finished", "Güncelleme tamamlandı";
    readonly_notice: "You can view this site but not change it.", "Bu siteyi görüntüleyebilirsiniz, değiştiremezsiniz.";
    pointing_title: "Domain, DNS and SSL", "Alan adı, DNS ve SSL";
    pointing_checking: "Checking DNS…", "DNS kontrol ediliyor…";
    pointing_check: "Check DNS", "DNS'i kontrol et";
    pointing_check_name: "Name to check", "Kontrol edilecek ad";
    pointing_this_server: "this server", "bu sunucu";
    pointing_server_addresses: "This server", "Bu sunucu";
    pointing_here: "Points to this server", "Bu sunucuyu gösteriyor";
    pointing_here_help: "Visitors of this name reach this server.", "Bu adı açan ziyaretçiler bu sunucuya gelir.";
    pointing_partly: "Partly elsewhere", "Kısmen başka yeri gösteriyor";
    pointing_partly_help: "Some records lead here and some do not. Remove or fix the others, or certificates and visitors may fail.", "Kayıtların bir kısmı burayı, bir kısmı başka yeri gösteriyor. Diğerlerini silin veya düzeltin; yoksa sertifika ve ziyaretler hata verebilir.";
    pointing_elsewhere: "Points to another address", "Başka bir IP'yi gösteriyor";
    pointing_elsewhere_help: "Visitors do not reach this server. Change the A (and AAAA) records at your DNS provider.", "Ziyaretçiler bu sunucuya gelmiyor. DNS sağlayıcınızda A (ve AAAA) kayıtlarını değiştirin.";
    pointing_cloudflare: "Behind Cloudflare", "Cloudflare arkasında";
    pointing_cloudflare_help: "Cloudflare answers for this name, so DNS cannot show which server it forwards to. Check the records in Cloudflare.", "Bu ad için Cloudflare yanıt veriyor; hangi sunucuya yönlendirdiği DNS'ten görülemez. Kayıtları Cloudflare'de kontrol edin.";
    pointing_missing: "No DNS record", "DNS kaydı yok";
    pointing_missing_help: "The name has no address. The record was removed, not created yet, or the domain registration has ended.", "Bu adın adresi yok. Kayıt silinmiş, henüz eklenmemiş ya da alan adı tescili bitmiş olabilir.";
    pointing_unknown: "Could not check", "Kontrol edilemedi";
    pointing_unknown_help: "DNS did not answer in time. Try again.", "DNS zamanında yanıt vermedi. Yeniden deneyin.";
    panel_through_proxy: "The name reaches this server through a proxy (for example Cloudflare): get the certificate without the DNS check", "Ad bu sunucuya bir proxy üzerinden ulaşıyor (örn. Cloudflare): sertifikayı DNS kontrolü olmadan al";
    update_rolled_back: "The new version did not start, so the previous one was put back. The panel and sites work as before.", "Yeni sürüm açılmadığı için önceki sürüm geri getirildi. Panel ve siteler eskisi gibi çalışıyor.";
    update_timed_out: "The update took too long and was stopped. Check the log, then try again.", "Güncelleme çok uzun sürdü ve durduruldu. Günlüğe bakıp yeniden deneyin.";
    update_failed: "The update failed. The reason is in the log below.", "Güncelleme başarısız oldu. Nedeni aşağıdaki günlükte.";
    migrate_title: "Move a server", "Sunucu taşı";
    migrate_hint: "Sign in to the old server over SSH (root, or a site's own user) and bring its sites and databases here, or over FTP/FTPS to bring the files of one site. The old server is only read. The password is not stored. From cPanel or Plesk, read as root, the customers' panel accounts, FTP users, database passwords and PHP cron jobs come along; mail and DNS do not.", "Eski sunucuya SSH ile (root veya bir sitenin kendi kullanıcısı) bağlanıp sitelerini ve veritabanlarını buraya alın; ya da FTP/FTPS ile tek bir sitenin dosyalarını alın. Eski sunucudan yalnızca okunur. Parola saklanmaz. cPanel veya Plesk'ten (root ile okunur) müşterilerin panel hesapları, FTP kullanıcıları, veritabanı parolaları ve PHP cron görevleri gelir; e-posta ve DNS taşınmaz.";
    migrate_panel: "Old panel", "Kaynak panel";
    migrate_host: "Server IP or host name", "Sunucu IP'si veya adı";
    migrate_port: "SSH port", "SSH portu";
    migrate_user: "User", "Kullanıcı";
    migrate_ftp_note: "Over FTP only the files of one site can be moved. The database is not moved: export it from the old server and import it here yourself.", "FTP ile yalnızca tek bir sitenin dosyaları taşınır. Veritabanı taşınmaz: eski sunucudan dışa aktarıp burada kendiniz içe aktarın.";
    migrate_ftp_folder: "Folder of the site on the FTP server", "Sitenin FTP sunucusundaki klasörü";
    migrate_ftp_folder_hint: "/ for the whole FTP account, or for example /htdocs/example.com", "Tüm FTP hesabı için /, ya da örneğin /htdocs/example.com";
    migrate_ftp_kind: "What the site is", "Site türü";
    migrate_ftp_static: "Static (no PHP)", "Statik (PHP yok)";
    migrate_ftp_insecure: "The FTP server has a self-signed certificate or no TLS. Connect anyway: the password can be read on the way.", "FTP sunucusunun sertifikası kendinden imzalı ya da TLS yok. Yine de bağlan: parola yolda okunabilir.";
    migrate_port_hint: "22 for SSH, 21 for FTP", "SSH için 22, FTP için 21";
    migrate_connecting: "Connecting to the old server and asking for its SSH key (up to 15 seconds) ...", "Eski sunucuya bağlanılıyor, SSH anahtarı isteniyor (en fazla 15 saniye) ...";
    migrate_listing: "Signing in and starting to read the sites ...", "Giriş yapılıyor, siteler okunmaya başlıyor ...";
    migrate_user_hint: "root moves every site and database. CloudPanel lets only root read its site list, and cPanel and Plesk are read only as root, so use root for them (SSH must allow root to sign in with a password), or move one site's files over FTP.", "root tüm siteleri ve veritabanlarını taşır. CloudPanel site listesini yalnızca root'a açar; cPanel ve Plesk de yalnızca root ile okunur; bu yüzden bu sunucularda root kullanın (SSH'ın root'un parolayla girişine izin vermesi gerekir) ya da tek bir sitenin dosyalarını FTP ile taşıyın.";
    migrate_password: "Password", "Parola";
    migrate_connect: "Connect", "Bağlan";
    migrate_key: "The server's key:", "Sunucunun anahtarı:";
    migrate_key_hint: "Check it on the old server with ssh-keygen -lf on its host key file. Your password is sent only to a server with this key.", "Eski sunucuda host anahtarı dosyasına ssh-keygen -lf çalıştırarak karşılaştırın. Parolanız yalnızca bu anahtara sahip sunucuya gönderilir.";
    migrate_list: "It is right, list the sites", "Doğru, siteleri listele";
    migrate_start: "Move the ticked sites", "Seçilen siteleri taşı";
    migrate_confirm: "Move the ticked sites to this server?", "Seçilen siteler bu sunucuya taşınsın mı?";
    migrate_none: "No site was found on that server.", "O sunucuda site bulunamadı.";
    migrate_failed: "That did not work. Why:", "Olmadı. Neden:";
    migrate_running: "Moving", "Taşınıyor";
    migrate_scanning: "Reading the old server", "Eski sunucu okunuyor";
    migrate_scan_log: "What was done on the old server", "Eski sunucuda yapılanlar";
    migrate_log: "Log of the move", "Taşıma günlüğü";
    migrate_database: "Databases on the old server", "Eski sunucudaki veritabanları";
    migrate_no_database: "none found: type the name", "bulunamadı: adını yazın";
    migrate_skip: "Skip this site", "Bu siteyi atla";
    migrate_cancel: "Cancel everything", "Tümünü iptal et";
    migrate_cancel_confirm: "Stop the move? Sites already moved stay.", "Taşıma durdurulsun mu? Taşınan siteler kalır.";
    migrate_retry: "Retry", "Yeniden dene";
    migrate_waiting: "Waiting", "Sırada";
    migrate_done: "Moved", "Taşındı";
    migrate_lost: "Not moved", "Taşınamadı";
    migrate_skipped: "Skipped", "Atlandı";
    migrate_step_1: "Fetching the files", "Dosyalar alınıyor";
    migrate_step_2: "Fetching the databases", "Veritabanları alınıyor";
    migrate_step_3: "Building the site", "Site kuruluyor";
    migrate_step_4: "Copying the files", "Dosyalar kopyalanıyor";
    migrate_step_5: "Loading the databases", "Veritabanları yükleniyor";
    migrate_refused: "That was not done. If the page was loaded again, type the password and connect again.", "İşlem yapılamadı. Sayfa yenilendiyse parolayı yazıp yeniden bağlanın.";
    update_confirm: "Update the panel now? Sites keep running; the panel restarts.", "Panel şimdi güncellensin mi? Siteler çalışmaya devam eder, panel yeniden başlar.";
    update_hint: "The release is downloaded and checked by the server itself. If the new version does not start, the previous one comes back.", "Sürümü sunucu kendisi indirir ve denetler. Yeni sürüm açılmazsa öncekine geri dönülür.";
    update_running: "Updating", "Güncelleniyor";
    run_history_panel: "Panel update history", "Panel güncelleme geçmişi";
    run_history_packages: "Service update history", "Servis güncelleme geçmişi";
    run_history_move: "Past moves", "Geçmiş taşıma işlemleri";
    run_none: "No entries.", "Kayıt yok.";
    run_download: "Download log", "Log olarak indir";
    run_delete: "Delete entry", "Kaydı sil";
    run_delete_confirm: "Delete this log? This cannot be undone.", "Bu kayıt silinsin mi? Geri alınamaz.";
    cache_mode: "Mode", "Mod";
    cache_mode_short: "Short (10 minutes)", "Kısa (10 dakika)";
    cache_mode_static: "Static HTML (for sites without sign-in)", "Statik HTML (üyeliksiz siteler için)";
    cache_days: "Keep pages for (days)", "Sayfaların tutulacağı süre (gün)";
    cache_skip: "Paths never cached (one per line)", "Önbelleğe alınmayacak yollar (satır başına bir)";
    cache_static_hint: "For company and brochure sites. Every page is answered from the store without running PHP, whatever the application says about caching, and cookies are removed from cached answers. Put pages with forms here. Signed-in visitors and POST requests always reach the application. After changing content, empty the cache.", "Tanıtım ve kurumsal siteler içindir. Her sayfa, uygulama ne derse desin, PHP çalışmadan önbellekten yanıtlanır ve önbellekli yanıtlardan çerezler kaldırılır. Form içeren sayfaları buraya yazın. Giriş yapmış ziyaretçiler ve POST istekleri her zaman uygulamaya gider. İçerik değiştirdikten sonra önbelleği temizleyin.";
    cache_warm: "Warm up: visit all pages now", "Isıt: tüm sayfaları şimdi gez";
    cache_warm_hint: "Reads the site's sitemap.xml and visits up to 2000 pages in the background, so the first visitor already gets a cached page.", "Sitenin sitemap.xml dosyasını okur ve arka planda en çok 2000 sayfayı gezer; ilk ziyaretçi de hazır sayfayı alır.";
    fetch_title: "Import from address", "Adresten dosya al";
    fetch_folder: "Folder to save into", "Kaydedilecek klasör";
    fetch_hint: "The server downloads the file itself, so a large file does not pass through your computer. http, https, ftp and ftps addresses work; for a protected one write ftp://user:password@host/path. The download runs as the site's own user.", "Dosyayı sunucu kendisi indirir; büyük dosyalar bilgisayarınızdan geçmez. http, https, ftp ve ftps adresleri çalışır; parolalı olanlar için ftp://kullanici:parola@sunucu/yol yazın. İndirme sitenin kendi kullanıcısıyla yapılır.";
    fetch_url: "File address", "Dosya adresi";
    fetch_name: "File name (empty: from the address)", "Dosya adı (boşsa adresten alınır)";
    fetch_extract: "Unpack the archive when it arrives", "İndirilince arşivi aç";
    fetch_scan: "Scan for malware when it arrives (inside the site folder)", "İndirilince zararlı yazılım taraması yap (site klasörü içinde)";
    fetch_start: "Start download", "İndirmeyi başlat";
    fetch_running: "Downloading", "İndiriliyor";
    fetch_done: "Downloaded", "İndirildi";
    fetch_failed: "Not downloaded", "İndirilemedi";
    fetch_refused: "The download was not accepted. Check the address, the folder and whether another download is running.", "İndirme kabul edilmedi. Adresi, klasörü ve başka bir indirmenin sürüp sürmediğini kontrol edin.";
    fetch_extracted: "The archive was unpacked.", "Arşiv açıldı.";
    fetch_extract_failed: "The archive could not be unpacked.", "Arşiv açılamadı.";
    fetch_scan_queued: "A malware scan was queued.", "Zararlı yazılım taraması sıraya alındı.";
    fetch_scan_not_possible: "The scan could not be queued (folder outside the site, or too many waiting).", "Tarama sıraya alınamadı (klasör site dışında ya da bekleyen çok).";
    update_log: "Log of the last update", "Son güncellemenin günlüğü";
    update_no_answer: "The server does not answer, which is normal while it restarts.", "Sunucu yanıt vermiyor; yeniden başlarken bu normaldir.";
    refresh: "Refresh", "Yenile";
    security_overview: "Overview", "Genel bakış";
    scan_title: "Malware scan", "Zararlı yazılım taraması";
    scan_intro: "Linux Malware Detect looks through the files for known malware. It only reports: nothing is moved, cleaned or deleted. Scans run in the background at the lowest priority.", "Linux Malware Detect dosyalarda bilinen zararlı yazılımları arar. Yalnızca raporlar: hiçbir şey taşınmaz, temizlenmez veya silinmez. Taramalar arka planda en düşük öncelikle çalışır.";
    scan_now: "Scan now", "Şimdi tara";
    scan_mode: "What to scan", "Neyi tara";
    scan_mode_full: "All files", "Tüm dosyalar";
    scan_mode_recent: "Files changed lately", "Son zamanda değişen dosyalar";
    scan_days: "Days back", "Kaç gün geriye";
    scan_folder: "Folder (optional)", "Klasör (isteğe bağlı)";
    scan_folder_hint: "A folder of the project, such as wp-content/uploads. Empty means the whole project.", "Projenin bir klasörü, örn. wp-content/uploads. Boş bırakılırsa tüm proje taranır.";
    scan_site: "Site", "Site";
    scan_all_sites: "All sites", "Tüm siteler";
    scan_list: "Recent scans", "Son taramalar";
    scan_what: "Scan", "Tarama";
    scan_result: "Result", "Sonuç";
    scan_clean: "Clean", "Temiz";
    scan_found: "Suspicious files", "Şüpheli dosya";
    scan_files: "files", "dosya";
    scan_none: "No scans yet.", "Henüz tarama yok.";
    scan_schedule: "Nightly scan", "Gece taraması";
    scan_schedule_on: "Scan every site once a day", "Her siteyi günde bir kez tara";
    scan_hour: "Hour (server time)", "Saat (sunucu saati)";
    release_notes: "Release notes", "Sürüm notları";
    updates_daily: "The server looks for news once a day and tells you in the notifications; nothing is installed unless you press the button.", "Sunucu günde bir kez yenilik arar ve bildirimlerde söyler; düğmeye basmadıkça hiçbir şey kurulmaz.";
    reboot_server: "Restart server", "Sunucuyu yeniden başlat";
    reboot_graceful: "Graceful restart", "Düzgün yeniden başlatma";
    reboot_graceful_hint: "Stops the services in order, saves what is open, then restarts. Use this normally.", "Servisleri sırayla durdurur, açık olanı kaydeder, sonra yeniden başlatır. Normalde bunu kullanın.";
    reboot_hard: "Hard reset", "Sert sıfırlama";
    reboot_hard_hint: "Restarts at once without stopping the services, like pressing the reset button. Data not yet written can be lost. Only when the graceful restart does not work.", "Servisleri durdurmadan hemen yeniden başlatır, sıfırlama düğmesi gibi. Henüz yazılmamış veri kaybolabilir. Yalnızca düzgün yeniden başlatma işe yaramazsa.";
    reboot_confirm: "The server goes offline for a minute or two and the panel is out of reach meanwhile. Continue?", "Sunucu bir iki dakika kapalı kalır ve panele bu sürede ulaşılamaz. Devam edilsin mi?";
    scan_clock: "Server time now:", "Sunucu saati şu an:";
    cs_search: "Search an address", "Adres ara";
    cs_search_button: "Search", "Ara";
    cs_turn_on: "Turn CrowdSec on", "CrowdSec'i aç";
    cs_turn_off: "Turn CrowdSec off", "CrowdSec'i kapat";
    cs_lookup_invalid: "That is not an IP address or network.", "Bu bir IP adresi veya ağ değil.";
    cs_lookup_failed: "CrowdSec did not answer, so the address could not be checked. Is it running?", "CrowdSec yanıt vermedi, adres denetlenemedi. Çalışıyor mu?";
    cs_not_banned: "is not banned", "yasaklı değil";
    cs_is_banned: "is banned", "yasaklı";
    cs_is_whitelisted: "This address is on the whitelist: it is never banned.", "Bu adres beyaz listede: asla yasaklanmaz.";
    cs_whitelist_add: "Add to the whitelist", "Beyaz listeye ekle";
    ftp_max_clients: "Most connections at once", "Aynı anda en çok bağlantı";
    ftp_per_ip: "Most connections per address", "Adres başına en çok bağlantı";
    ftp_idle: "Close idle connections after (minutes)", "Boşta kalan bağlantıyı kapat (dakika)";
    scan_schedule_save: "Save schedule", "Zamanlamayı kaydet";
    scan_note: "The tool and its signatures are installed by the installer. Hits are only reports: check each file before deleting it, since a few are false alarms.", "Araç ve imzaları kurulum betiğiyle gelir. Bulgular yalnızca rapordur: bazıları yanlış alarm olabileceğinden silmeden önce her dosyayı kontrol edin.";
    error_cron_limit: "A site can have at most 20 scheduled tasks.", "Bir siteye en fazla 20 zamanlanmış görev eklenebilir.";
    error_cron_inactive: "Tasks can only be added to a site that is set up.", "Görevler yalnızca kurulumu tamamlanmış siteye eklenebilir.";
    log_access: "OpenResty access", "OpenResty erişim";
    log_error: "OpenResty error", "OpenResty hata";
    log_php_fpm: "PHP-FPM", "PHP-FPM";
    log_php_error: "PHP errors", "PHP hataları";
    logs_read_only: "Read-only, newest lines last", "Salt okunur, en yeni satırlar sonda";
    logs_lines: "Lines", "Satır";
    logs_filter: "Filter", "Süzgeç";
    logs_filter_hint: "Plain text, case is ignored. Not a pattern.", "Düz metin, büyük/küçük harf önemsiz. Desen değildir.";
    logs_auto: "Auto refresh", "Otomatik yenile";
    logs_auto_off: "Off", "Kapalı";
    logs_refresh: "Refresh", "Yenile";
    logs_clear: "Clear log", "Logu sil";
    logs_clear_confirm: "Empty this log and delete its older copies? This cannot be undone.", "Bu log boşaltılsın ve eski kopyaları silinsin mi? Bu işlem geri alınamaz.";
    logs_download: "Download .log", "İndir (.log)";
    logs_filter_refused: "The filter was not used: it must be 1 to 100 characters of text.", "Süzgeç kullanılmadı: 1 ile 100 karakter arasında metin olmalı.";
    logs_empty: "Nothing to show: the log is empty or no line matches.", "Gösterilecek bir şey yok: günlük boş veya hiçbir satır eşleşmiyor.";
    logs_missing: "This log has not been written yet.", "Bu günlük henüz yazılmadı.";
    logs_refused: "This log cannot be read: it is not a regular file.", "Bu günlük okunamıyor: düzenli bir dosya değil.";
    logs_unavailable: "The log could not be read. The daemon may be unavailable.", "Günlük okunamadı. Daemon yanıt vermiyor olabilir.";
    users: "Users", "Kullanıcılar";
    on: "on", "açık";
    off: "off", "kapalı";
    new_user: "New user", "Yeni kullanıcı";
    add_user: "Add user", "Kullanıcı ekle";
    no_sites_found: "No site matches.", "Eşleşen site yok.";
    site_search_hint: "Type part of a domain and pick from the list.", "Alan adının bir kısmını yazın, listeden seçin.";
    add_new: "Add new", "Yeni ekle";
    new_title: "What do you want to add?", "Ne eklemek istiyorsunuz?";
    search_username: "Search by user name", "Kullanıcı adına göre ara";
    all_roles: "All roles", "Tüm roller";
    two_factor_any: "2FA: any", "2FA: hepsi";
    no_user_found: "No user matches the filters.", "Filtrelere uyan kullanıcı yok.";
    change_password: "Change password", "Parolayı değiştir";
    repeat_password: "New password again", "Yeni parola (tekrar)";
    server_ip: "Server IP addresses", "Sunucu IP adresleri";
    server_ip_hint: "One address per line, IPv4 and IPv6. Shown with each site and in SFTP details. Empty uses the detected addresses.", "Her satıra bir adres, IPv4 ve IPv6. Her sitede ve SFTP bilgilerinde gösterilir. Boş bırakılırsa algılanan adresler kullanılır.";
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
    fm_refused: "That is not allowed. The main folders and the project folder (htdocs/your-domain) stay in place: delete what is inside them, or delete the site.", "Buna izin verilmiyor. Ana klasörler ve proje klasörü (htdocs/alan-adiniz) yerinde kalır: içindekileri silin ya da siteyi silin.";
    db_login_hint: "Sign in to the database with the user shown next to it. The password is shown once, when it is made; set a new one below if you lose it.", "Veritabanına yanındaki kullanıcıyla girin. Parola oluşturulurken bir kez gösterilir; kaybederseniz aşağıdan yenisini verin.";
    db_user_hint: "The name the application signs in with. Leave empty to use the database name.", "Uygulamanın giriş yaptığı ad. Boş bırakırsanız veritabanı adı kullanılır.";
    db_user_placeholder: "same as the database", "veritabanıyla aynı";
    db_manager_off_ask: "The database manager is off. Ask an administrator to turn it on.", "Veritabanı yöneticisi kapalı. Bir yöneticiden açmasını isteyin.";
    db_password_hint: "Any password you like. Leave empty to make a strong one. The bar only shows how strong it is.", "Dilediğiniz parolayı yazabilirsiniz. Boş bırakırsanız güçlü bir parola üretilir. Çubuk yalnızca ne kadar güçlü olduğunu gösterir.";
    strength_labels: "Weak|Fair|Good|Strong", "Zayıf|Orta|İyi|Güçlü";
    db_password_placeholder: "empty = generate", "boş = üret";
    fm_filter: "Filter this folder", "Bu klasörü süz";
    fm_search: "Search names", "Ad ara";
    fm_search_content: "Also search inside files", "Dosya içinde de ara";
    fm_search_go: "Search", "Ara";
    fm_search_none: "Nothing found.", "Bir şey bulunamadı.";
    fm_search_cut: "The search stopped at its limit. Narrow it down.", "Arama sınıra ulaşıp durdu. Daraltın.";
    fm_search_results: "Search results", "Arama sonuçları";
    fm_hidden: "Show hidden files", "Gizli dosyaları göster";
    fm_copy: "Copy", "Kopyala";
    fm_cut: "Cut", "Kes";
    fm_paste: "Paste", "Yapıştır";
    fm_duplicate: "Duplicate", "Çoğalt";
    fm_archive: "Archive", "Arşivle";
    fm_repair: "Repair ownership", "Sahipliği onar";
    fm_repair_hint: "Gives the selected items back to this site's own user. Links and other mounts are left alone.", "Seçilenleri bu sitenin kendi kullanıcısına geri verir. Bağlar ve başka bağlama noktaları bırakılır.";
    fm_repaired: "Ownership repaired", "Sahiplik onarıldı";
    fm_changed: "changed", "değişti";
    fm_skipped: "skipped", "atlandı";
    fm_copy_path: "Copy path", "Yolu kopyala";
    fm_copied: "Path copied", "Yol kopyalandı";
    fm_open: "Open", "Aç";
    fm_go: "Go", "Git";
    fm_path_input: "Path", "Yol";
    fm_owner: "Owner:Group", "Sahip:Grup";
    fm_actions: "Actions", "İşlemler";
    fm_more: "More", "Daha fazla";
    fm_extract_here: "Extract into this folder", "Bu klasöre çıkar";
    fm_extract_named: "Extract into a new folder named after the archive", "Arşivin adıyla yeni klasöre çıkar";
    fm_extract_custom: "Extract into another folder", "Başka bir klasöre çıkar";
    fm_extract_custom_hint: "Path from the site folder, such as htdocs/site", "Site klasöründen yol, örneğin htdocs/site";
    fm_overwrite: "Overwrite existing files", "Var olan dosyaların üzerine yaz";
    fm_skip: "Skip existing files", "Var olan dosyaları atla";
    fm_extracted: "Extracted", "Çıkarıldı";
    fm_files: "files", "dosya";
    fm_archive_name: "Archive name", "Arşiv adı";
    fm_archive_dest: "Save in folder", "Kaydedileceği klasör";
    fm_replace_archive: "An archive with that name exists. Replace it?", "Bu adda bir arşiv var. Üzerine yazılsın mı?";
    fm_perm_owner: "Owner", "Sahip";
    fm_perm_group: "Group", "Grup";
    fm_perm_public: "Public", "Herkes";
    fm_perm_read: "Read", "Oku";
    fm_perm_write: "Write", "Yaz";
    fm_perm_exec: "Execute", "Çalıştır";
    fm_perm_octal: "Octal", "Sekizlik";
    fm_recursive: "Apply to everything inside", "İçindekilerin tümüne uygula";
    fm_scope_both: "Files and folders", "Dosyalar ve klasörler";
    fm_scope_files: "Only files", "Yalnızca dosyalar";
    fm_scope_dirs: "Only folders", "Yalnızca klasörler";
    fm_preset_files: "Files 0644", "Dosyalar 0644";
    fm_preset_dirs: "Folders 0755", "Klasörler 0755";
    fm_check_syntax: "Check syntax", "Sözdizimi denetle";
    fm_syntax_ok: "No syntax errors", "Sözdizimi hatası yok";
    fm_syntax_unchecked: "No syntax check for this file type", "Bu dosya türü için sözdizimi denetimi yok";
    fm_syntax_found: "Syntax error detected", "Sözdizimi hatası tespit edildi";
    fm_syntax_save_anyway: "A syntax error was detected. Save anyway?", "Sözdizimi hatası tespit edildi. Yine de kaydetmek istiyor musunuz?";
    fm_line: "line", "satır";
    fm_goto_line: "Go to line", "Satıra git";
    fm_wrap: "Wrap lines", "Satırları kaydır";
    fm_fullscreen: "Full screen", "Tam ekran";
    fm_find: "Find", "Bul";
    fm_replace: "Replace", "Değiştir";
    fm_replace_all: "Replace all", "Tümünü değiştir";
    fm_next: "Next", "Sonraki";
    fm_preview: "Preview", "Önizleme";
    fm_dimensions: "Dimensions", "Boyutlar";
    fm_unsaved: "Unsaved changes", "Kaydedilmemiş değişiklikler";
    fm_upload_cancel: "Cancel upload", "Yüklemeyi iptal et";
    fm_cancelled: "Upload cancelled", "Yükleme iptal edildi";
    fm_per_second: "per second", "saniyede";
    fm_selected: "selected", "seçili";
    fm_fold: "Fold", "Katla";
    fm_paste_conflict: "Something with that name is already here. A copy is made with a new name.", "Bu adda bir öğe var. Yeni adla kopya yapılır.";
    fm_no_name: "Name", "Ad";
    job_apply: "Applying site settings", "Site ayarlarını uygulama";
    job_flush: "Flushing the cache", "Önbelleği temizleme";
    error_password_length: "A password needs 12 to 256 characters.", "Parola 12 ile 256 karakter arasında olmalıdır.";
    error_self: "You cannot remove your own account.", "Kendi hesabınızı kaldıramazsınız.";
    error_repeat: "The new passwords did not match.", "Yeni parolalar eşleşmedi.";
    account: "Account", "Hesap";
    no_assigned_sites: "No site is assigned to you yet.", "Size henüz bir site atanmadı.";
    role: "Role", "Rol";
    role_admin: "Administrator", "Yönetici";
    role_manager: "Site manager", "Site yöneticisi";
    role_hint: "A site manager sees only the ticked sites, without their vhost and without deleting them.",
        "Site yöneticisi yalnızca işaretli siteleri görür; vhost'larını düzenleyemez ve siteyi silemez.";
    max_sites: "Maximum number of sites", "En fazla site sayısı";
    max_sites_hint: "Applies to Site Managers. Administrators have no site limit.",
        "Site yöneticileri için geçerlidir. Yöneticilerin site sınırı yoktur.";
    unlimited: "Unlimited", "Sınırsız";
    error_site_limit: "The selected sites exceed this user's maximum site count.",
        "Seçilen siteler kullanıcının site sınırını aşıyor.";
    error_limit: "The user has reached their site limit. Choose another user or adjust their limit.",
        "Kullanıcı site sınırına ulaştı. Başka kullanıcı seçin veya site sınırını artırın.";
    edit_access: "Change access", "Yetkiyi değiştir";
    error_last_admin: "The last administrator cannot be changed.", "Son yönetici değiştirilemez.";
    error_conflict: "Add a user first, or this entry is already there.",
        "Önce bir kullanıcı ekleyin ya da bu kayıt zaten var.";
    error_daemon: "The background service could not do it. Its log says why.",
        "Arka plan servisi bunu yapamadı. Nedeni servis günlüğünde.";
    error_short_password: "A password needs 8 to 128 characters.", "Parola 8 ile 128 karakter arasında olmalıdır.";
    database_engines: "Databases", "Veritabanları";
    databases_in_sites: "The databases of a site are managed in its own Databases tab.",
        "Sitelerin veritabanları her sitenin kendi Veritabanları sekmesinden yönetilir.";
    error_dns_not_here: "This name does not point to this server yet. Add an A record with this server's address at your DNS provider, wait a few minutes, and try again.", "Bu ad henüz bu sunucuyu göstermiyor. DNS sağlayıcınızda bu sunucunun adresiyle bir A kaydı ekleyin, birkaç dakika bekleyin ve yeniden deneyin.";
    panel_secure_title: "Sign in over HTTPS with a name", "Bir adla HTTPS üzerinden girin";
    panel_secure_text: "Type the name you want for this panel (for example panel.example.com) and press the button. If the name points to this server, the panel gets a free Let's Encrypt certificate and you sign in at https://that-name from then on. The address with the port closes.", "Bu panel için istediğiniz adı yazın (örneğin panel.example.com) ve düğmeye basın. Ad bu sunucuyu gösteriyorsa panel ücretsiz bir Let's Encrypt sertifikası alır ve bundan sonra https://o-ad üzerinden girersiniz. Port'lu adres kapanır.";
    panel_secure_get: "Get SSL and switch to this name", "SSL al ve bu ada geç";
    panel_secure_need_dns: "Before you press it: the name's A record has to point to", "Düğmeye basmadan önce: adın A kaydı şunu göstermelidir";
    panel_manual: "Manual setup (port, own certificate)", "Elle ayar (port, kendi sertifikanız)";
    acme_advanced: "Advanced: test servers", "Gelişmiş: deneme sunucuları";
    acme_advanced_text: "Let's Encrypt limits how many certificates and failed tries a name may have per week. If you are only trying the setup, switch the test servers on: they have no such limit, but browsers do not trust their certificates. Leave it off for a real server.", "Let's Encrypt, bir ad için haftalık sertifika ve başarısız deneme sayısını sınırlar. Kurulumu yalnızca deniyorsanız deneme sunucularını açın: bu sınırlar yoktur ama tarayıcılar sertifikalarına güvenmez. Gerçek sunucuda kapalı bırakın.";
    roles_title: "Roles and permissions", "Roller ve izinler";
    roles_intro: "A role is a name and what it lets someone do with sites. A user can hold several roles and gets everything they allow together. A user with no role still sees only the sites assigned to them.", "Rol, bir ad ve sitelerle ilgili neye izin verdiğidir. Bir kullanıcı birden fazla role sahip olabilir ve hepsinin izinlerini birlikte alır. Rolü olmayan kullanıcı yine yalnızca kendine atanmış siteleri görür.";
    roles_limits: "Roles only reach sites. Server pages (users, security, settings, backups, database engines), the vhost editor and API keys stay with administrators. A role that only reads cannot open the file manager, the logs or the SSH keys, since those can hold passwords.", "Roller yalnızca sitelere uzanır. Sunucu sayfaları (kullanıcılar, güvenlik, ayarlar, yedekler, veritabanı motorları), vhost düzenleyicisi ve API anahtarları yöneticilerde kalır. Yalnızca okuyan rol dosya yöneticisini, günlükleri ve SSH anahtarlarını açamaz; çünkü bunlar parola içerebilir.";
    role_name: "Role name", "Rol adı";
    role_name_hint: "For example Staff or Support.", "Örneğin Personel ya da Destek.";
    role_new: "New role", "Yeni rol";
    role_members: "Who holds this role", "Bu role sahip olanlar";
    role_no_managers: "There are no site managers yet. Add a user with the Site Manager role first.", "Henüz site yöneticisi yok. Önce Site Yöneticisi rolüyle bir kullanıcı ekleyin.";
    role_nothing: "allows nothing", "hiçbir şeye izin vermez";
    perm_sites_view: "View all sites", "Tüm siteleri görüntüle";
    perm_sites_view_hint: "Opens every site and lists it, but cannot change anything.", "Her siteyi açıp listeleyebilir, hiçbir şeyi değiştiremez.";
    perm_sites_edit: "Manage all sites", "Tüm siteleri yönet";
    perm_sites_edit_hint: "Changes every site as if it were assigned to them. Includes viewing.", "Her siteyi kendisine atanmış gibi değiştirir. Görüntülemeyi de içerir.";
    db_manager: "Database manager", "Veritabanı yöneticisi";
    db_manager_text: "Adminer, a single-file tool to browse and edit the databases of MariaDB and PostgreSQL, runs on its own port as a service with no access to your sites. Sign in with a database user and its password; it lists only what that user may see.", "Adminer, MariaDB ve PostgreSQL veritabanlarını gezmek ve düzenlemek için tek dosyalık bir araçtır; kendi portunda, sitelerinize erişimi olmayan bir servis olarak çalışır. Bir veritabanı kullanıcısı ve parolasıyla girilir; yalnızca o kullanıcının görebildiğini gösterir.";
    db_manager_warning: "It is served over HTTPS on its own port, only to signed-in administrators; without a panel domain the certificate is self-signed and the browser warns once. It switches itself off after 30 minutes without a visit; turn it off sooner when you are done.", "Kendi portunda HTTPS ile ve yalnızca oturum açmış yöneticilere sunulur; panele alan adı verilmemişse sertifika kendinden imzalıdır ve tarayıcı bir kez uyarır. 30 dakika hiç kullanılmazsa kendiliğinden kapanır; işiniz bitince daha önce de kapatabilirsiniz.";
    db_manager_text_pma: "phpMyAdmin, a web tool to browse and edit the MariaDB databases, runs on its own port as a service with no access to your sites. Sign in with a database user and its password; it lists only what that user may see. It does not open PostgreSQL.", "phpMyAdmin, MariaDB veritabanlarını gezmek ve düzenlemek için bir web aracıdır; kendi portunda, sitelerinize erişimi olmayan bir servis olarak çalışır. Bir veritabanı kullanıcısı ve parolasıyla girilir; yalnızca o kullanıcının görebildiğini gösterir. PostgreSQL'i açmaz.";
    db_manager_open: "Open the database manager", "Veritabanı yöneticisini aç";
    db_manager_site_hint: "Opens this database in the manager, already signed in. No password to type.", "Bu veritabanını yönetici içinde, giriş yapılmış olarak açar. Parola yazmanız gerekmez.";
    error_manager_off: "The database manager is off. The administrator turns it on.", "Veritabanı yöneticisi kapalı. Yönetici açar.";
    error_manager_tool: "The chosen manager cannot open this database engine. The administrator can pick Adminer.", "Seçili yönetici bu veritabanı motorunu açamıyor. Yönetici Adminer seçebilir.";
    error_manager_failed: "The database could not be opened. Is its engine running?", "Veritabanı açılamadı. Motoru çalışıyor mu?";
    db_manager_pma_only: "phpMyAdmin opens MariaDB only. Choose Adminer in the Admin Area to open PostgreSQL.", "phpMyAdmin yalnızca MariaDB açar. PostgreSQL için Admin Area'dan Adminer seçin.";
    db_tool: "Program", "Program";
    db_tool_adminer: "Adminer (MariaDB and PostgreSQL, one small file)", "Adminer (MariaDB ve PostgreSQL, tek küçük dosya)";
    db_tool_pma: "phpMyAdmin (MariaDB only, needs PHP 8.3)", "phpMyAdmin (yalnızca MariaDB, PHP 8.3 ister)";
    db_admin_title: "Administrator login for the manager", "Yönetici için giriş bilgisi";
    db_admin_text: "A database's own user sees only that database. To see every database of an engine, make an administrator login here: the manager signs in with it. The password is shown once and is not kept; make a new one whenever you need it.", "Bir veritabanının kendi kullanıcısı yalnızca o veritabanını görür. Bir motorun tüm veritabanlarını görmek için burada yönetici girişi oluşturun; yönetici bununla girer. Parola bir kez gösterilir ve saklanmaz; gerektikçe yenisini oluşturun.";
    db_admin_make: "Make or renew the login", "Girişi oluştur ya da yenile";
    db_admin_shown: "Administrator login", "Yönetici girişi";
    db_admin_warning: "This login can change every database of the engine. Over plain HTTP the password is not encrypted.", "Bu giriş motorun tüm veritabanlarını değiştirebilir. Düz HTTP üzerinde parola şifrelenmez.";
    engine_running: "running", "çalışıyor";
    engine_stopped: "stopped", "durdu";
    restart: "Restart", "Yeniden başlat";
    performance_profile: "Performance profile", "Performans profili";
    profile_hint: "Applying writes these values and restarts the database engines; sites lose their database for a moment.",
        "Uygulamak bu değerleri yazar ve veritabanı motorlarını yeniden başlatır; siteler kısa süre veritabanına erişemez.";
    profile_low_ram: "Low memory", "Düşük bellek";
    profile_balanced: "Balanced", "Dengeli";
    profile_high_traffic: "High traffic", "Yoğun trafik";
    recommended: "Recommended", "Önerilen";
    current_profile: "Chosen", "Seçili";
    apply: "Apply", "Uygula";
    search: "Search", "Ara";
    search_placeholder: "Search the panel…", "Panelde ara…";
    search_none: "Nothing found.", "Bir şey bulunamadı.";
    search_pages: "Pages and settings", "Sayfalar ve ayarlar";
    cache_title: "Cache", "Önbellek";
    cache_text: "Choose what this site uses, or neither. Each one is separate and only for this site. Connection details appear next to the ones you turn on.", "Bu sitenin hangisini kullanacağını seçin, ya da hiçbirini. Her biri ayrıdır ve yalnızca bu siteye aittir. Bağlantı bilgileri açtığınız önbelleğin yanında görünür.";
    varnish_connect_text: "Varnish needs no connection details: it sits in front of the site and answers visitors from memory on its own. Nothing to enter in your CMS.", "Varnish için bağlantı bilgisi gerekmez: sitenin önünde durur ve ziyaretçilere kendiliğinden bellekten cevap verir. CMS'inize bir şey girmeniz gerekmez.";
    varnish_connect_purge: "After a change that must show at once, use Purge cache. Paths in the exclude list are never cached.", "Hemen görünmesi gereken bir değişiklikten sonra Önbelleği temizle düğmesini kullanın. Hariç tutma listesindeki yollar hiçbir zaman önbelleğe alınmaz.";
    varnish: "Varnish cache", "Varnish önbelleği";
    memcached_intro: "This site's own Memcached, reached through a socket only this site can open. It has no TCP port. In CPalius CMF put the socket path in the host field; the port is ignored.", "Bu sitenin kendi Memcached'i; yalnızca bu sitenin açabildiği bir soketten erişilir, TCP portu yoktur. CPalius CMF'de sunucu alanına soket yolunu yazın; port dikkate alınmaz.";
    memcached_enable: "Run Memcached for this site", "Bu site için Memcached çalıştır";
    varnish_probe: "Status check address", "Durum denetimi adresi";
    varnish_intro: "Keeps pages in memory in front of the site. Requests with a session cookie or a login are never cached.",
        "Sayfaları sitenin önünde bellekte tutar. Oturum çerezi veya giriş bilgisi taşıyan istekler önbelleğe alınmaz.";
    varnish_enable: "Use Varnish for this site", "Bu site için Varnish kullan";
    varnish_exclude: "Paths never cached, one per line", "Önbelleğe alınmayacak yollar, her satıra bir tane";
    purge_cache: "Purge cache", "Önbelleği temizle";
    job_purge: "Purging the cache", "Önbelleği temizleme";
    basic_auth: "Password protection", "Parola koruması";
    basic_auth_intro: "Visitors must give a user name and password before they see the site (HTTP Basic Auth). Without TLS the password travels unencrypted.",
        "Ziyaretçiler siteyi görmeden önce kullanıcı adı ve parola girer (HTTP Basic Auth). TLS olmadan parola şifresiz iletilir.";
    basic_auth_enable: "Ask for a password", "Parola iste";
    hardening: "Hardening", "Sıkılaştırma";
    hardening_intro: "Editor backups, database dumps and key files (.bak, .sql, .env, .pem, .key and the like) are never served, and on WordPress password guessing is slowed down. The rest you can choose.", "Düzenleyici yedekleri, veritabanı dökümleri ve anahtar dosyaları (.bak, .sql, .env, .pem, .key ve benzeri) hiçbir zaman sunulmaz; WordPress'te parola denemeleri yavaşlatılır. Gerisini siz seçersiniz.";
    security_headers: "Security headers", "Güvenlik başlıkları";
    security_headers_hint: "Stops other sites showing this one in a frame and browsers guessing file types. Switch off if your pages are meant to be embedded elsewhere.", "Başka sitelerin bu siteyi çerçeve içinde göstermesini ve tarayıcıların dosya türü tahmin etmesini engeller. Sayfalarınız başka yerlere gömülecekse kapatın.";
    hsts: "Always use HTTPS (HSTS)", "Her zaman HTTPS (HSTS)";
    hsts_hint: "Browsers remember this for a year and refuse plain HTTP. Turn it on once the certificate works; it has no effect without one.", "Tarayıcılar bunu bir yıl hatırlar ve düz HTTP'yi reddeder. Sertifika çalıştıktan sonra açın; sertifika yoksa etkisizdir.";
    hsts_gap: "HSTS is on, but this site does not send visitors from HTTP to HTTPS by itself. Turn on the HTTPS redirect first, or a first visit over HTTP stays unprotected and a certificate that stops working locks visitors out for a year.", "HSTS açık ama bu site ziyaretçileri HTTP'den HTTPS'e kendiliğinden yönlendirmiyor. Önce HTTPS yönlendirmesini açın; yoksa ilk HTTP ziyareti korumasız kalır ve sertifika çalışmaz olursa ziyaretçiler bir yıl siteye giremez.";
    hsts_gap_link: "SSL/TLS: redirect HTTP to HTTPS", "SSL/TLS: HTTP'yi HTTPS'e yönlendir";
    block_xmlrpc: "Block xmlrpc.php", "xmlrpc.php dosyasını engelle";
    block_xmlrpc_hint: "A common target of password attacks. Switch off only if the WordPress mobile app or Jetpack needs it.", "Parola saldırılarının sık hedefidir. Yalnızca WordPress mobil uygulaması ya da Jetpack gerekiyorsa kapatın.";
    cloudflare_only: "Only Cloudflare traffic", "Yalnızca Cloudflare trafiği";
    cloudflare_only_intro: "Lets in only requests that came through Cloudflare, so only filtered traffic reaches the site; direct hits on the server address get 403. The site must be proxied through Cloudflare (orange cloud) or no visitor gets in. Certificate checks from Let's Encrypt are let through. The visitor's own address is read from Cloudflare's header, so logs and IP rules see it.",
        "Yalnızca Cloudflare üzerinden gelen istekleri alır; siteye sadece süzülmüş trafik ulaşır, sunucu adresine doğrudan gelenler 403 alır. Site Cloudflare üzerinden yayınlanmalıdır (turuncu bulut), yoksa hiçbir ziyaretçi giremez. Let's Encrypt sertifika denetimi geçirilir. Ziyaretçinin kendi adresi Cloudflare'in başlığından okunur, günlükler ve IP kuralları onu görür.";
    cloudflare_only_enable: "Accept only Cloudflare traffic", "Yalnızca Cloudflare trafiğini kabul et";
    auth_needs_user: "Add a user first.", "Önce bir kullanıcı ekleyin.";
    add: "Add", "Ekle";
    ip_rules: "IP rules", "IP kuralları";
    ip_rules_intro: "Blocked addresses are refused first. With at least one allow rule, every other address is refused too.",
        "Önce engellenen adresler reddedilir. En az bir izin kuralı varsa diğer tüm adresler de reddedilir.";
    rule: "Rule", "Kural";
    allow: "Allow", "İzin ver";
    block: "Block", "Engelle";
    network: "Address or network", "Adres veya ağ";
    no_rules: "No rules: every address may visit.", "Kural yok: her adres ziyaret edebilir.";
    system_summary: "System", "Sistem";
    os: "Operating system", "İşletim sistemi";
    kernel: "Kernel", "Çekirdek (kernel)";
    hostname: "Hostname", "Sunucu adı";
    uptime: "Uptime", "Çalışma süresi";
    processor: "Processor", "İşlemci";
    cores: "cores", "çekirdek";
    unit_day: "d", "gün";
    unit_hour: "h", "sa";
    unit_minute: "min", "dk";
    monitoring: "Monitoring", "İzleme";
    time_range: "Time range", "Zaman aralığı";
    site_dashboard: "Dashboard", "Gösterge paneli";
    site_overview: "Site overview", "Site özeti";
    summary_days_left: "days left", "gün kaldı";
    summary_cert_expired: "expired", "süresi dolmuş";
    summary_none: "none", "yok";
    summary_auto_backup: "Automatic backup", "Otomatik yedek";
    summary_cron: "Scheduled tasks", "Zamanlanmış görevler";
    site_limits: "Limits", "Sınırlar";
    res_memory: "Memory", "Bellek";
    res_cpu: "CPU", "İşlemci";
    traffic_month: "Traffic this month", "Bu ayki trafik";
    disk_files: "Disk (site files)", "Disk (site dosyaları)";
    db_sizes: "Database sizes", "Veritabanı boyutları";
    unknown_size: "unknown", "bilinmiyor";
    loading_stats: "Counting …", "Hesaplanıyor …";
    chart_site_cpu: "CPU use (% of one core)", "İşlemci kullanımı (bir çekirdeğin %'si)";
    chart_site_memory: "Memory in use (MB)", "Kullanılan bellek (MB)";
    chart_cpu: "CPU usage (%)", "İşlemci kullanımı (%)";
    chart_memory: "Memory and swap (%)", "Bellek ve swap (%)";
    chart_disk: "Disk I/O (MB/s)", "Disk G/Ç (MB/s)";
    chart_network: "Network traffic (MB/s)", "Ağ trafiği (MB/s)";
    chart_load: "Load average", "Yük ortalaması";
    chart_sites: "Busiest sites", "En çok kaynak kullanan siteler";
    disk_used: "Disk used", "Disk doluluğu";
    no_data_yet: "No data yet.", "Henüz veri yok.";
    series_user: "User", "Kullanıcı";
    series_system: "System", "Sistem";
    series_iowait: "I/O wait", "G/Ç bekleme";
    series_memory: "Memory", "Bellek";
    series_swap: "Swap", "Swap";
    series_read: "Read", "Okuma";
    series_write: "Write", "Yazma";
    series_rx: "in", "gelen";
    series_tx: "out", "giden";
    daemon_silent: "The background service does not answer, so there are no numbers.",
        "Arka plan servisi yanıt vermiyor; bu yüzden değerler gösterilemiyor.";
    processes: "Running processes", "Çalışan süreçler";
    filter_all: "All", "Tümü";
    filter_system: "System", "Sistem";
    process_user: "User", "Kullanıcı";
    command: "Command", "Komut";
    process_state: "State", "Durum";
    timezone: "Time zone", "Saat dilimi";
    instance: "Components", "Bileşenler";
    server_name: "Server name (hostname)", "Sunucu adı (hostname)";
    menu_server: "Server", "Sunucu";
    menu_manage: "Management", "Yönetim";
    events: "Events", "Olaylar";
    change_done: "Done. The server took the change.", "Tamamlandı. Sunucu değişikliği uyguladı.";
    system_services: "System services", "Sistem servisleri";
    instance_overview: "Overview", "Genel bakış";
    service_settings: "Service settings", "Servis ayarları";
    service: "Service", "Servis";
    mariadb_settings: "MariaDB settings", "MariaDB ayarları";
    mariadb_not_installed: "MariaDB is not installed on this server.", "Bu sunucuda MariaDB kurulu değil.";
    settings_profile_hint: "Leave a number empty to keep the value of the performance profile (Databases).", "Bir sayıyı boş bırakırsanız performans profilindeki değer (Veritabanları) kullanılır.";
    mariadb_restart_note: "Saving restarts MariaDB; connections drop for a few seconds. The settings are tested first, and the old ones come back if MariaDB does not start.", "Kaydetmek MariaDB'yi yeniden başlatır; bağlantılar birkaç saniye kesilir. Ayarlar önce sınanır, MariaDB açılmazsa eskiler geri gelir.";
    mariadb_connections: "Maximum connections", "En fazla bağlantı";
    mariadb_buffer_pool: "InnoDB buffer pool (MB)", "InnoDB arabellek havuzu (MB)";
    mariadb_packet: "Maximum packet size (MB)", "En büyük paket boyutu (MB)";
    mariadb_slow_log: "Log slow queries", "Yavaş sorguları kaydet";
    mariadb_slow_seconds: "Slow query threshold (seconds)", "Yavaş sorgu eşiği (saniye)";
    postgresql_settings: "PostgreSQL settings", "PostgreSQL ayarları";
    postgresql_not_installed: "PostgreSQL is not installed on this server.", "Bu sunucuda PostgreSQL kurulu değil.";
    postgresql_restart_note: "Saving restarts every PostgreSQL cluster; connections drop for a few seconds. The settings are tested first, and the old ones come back if a cluster does not start.", "Kaydetmek tüm PostgreSQL kümelerini yeniden başlatır; bağlantılar birkaç saniye kesilir. Ayarlar önce sınanır, bir küme açılmazsa eskiler geri gelir.";
    postgresql_shared_buffers: "Shared buffers (MB)", "Paylaşımlı arabellek (MB)";
    postgresql_work_mem: "Memory per sort (MB)", "Sıralama başına bellek (MB)";
    postgresql_slow_ms: "Log statements slower than (ms)", "Şu süreden yavaş sorguları kaydet (ms)";
    redis_settings: "Redis settings", "Redis ayarları";
    redis_not_installed: "Redis is not installed on this server.", "Bu sunucuda Redis kurulu değil.";
    redis_scope_note: "These apply to the Redis of every site that has one. Each site keeps its own memory limit.", "Bunlar Redis'i olan her sitenin Redis'ine uygulanır. Bellek sınırını her site kendisi belirler.";
    redis_policy: "When memory is full", "Bellek dolunca";
    redis_policy_hint: "volatile-* removes only keys that expire, so queued jobs stay; allkeys-* may remove queued jobs too; noeviction refuses new writes.", "volatile-* yalnızca süresi dolan anahtarları siler, kuyruktaki işler kalır; allkeys-* kuyruktaki işleri de silebilir; noeviction yeni yazmayı reddeder.";
    redis_idle_timeout: "Close idle clients after (seconds)", "Boşta kalan istemciyi şu süre sonra kapat (sn)";
    redis_idle_timeout_hint: "0 never closes them.", "0 hiç kapatmaz.";
    redis_max_clients: "Maximum clients", "En fazla istemci";
    redis_restart_note: "Saving restarts the Redis of every site that has one; their caches are emptied. The settings are tested by the restart, and the old ones come back if a site's Redis does not start.", "Kaydetmek Redis'i olan her sitenin Redis'ini yeniden başlatır; önbellekleri boşalır. Ayarlar yeniden başlatmayla sınanır, bir sitenin Redis'i açılmazsa eskiler geri gelir.";
    openresty_settings: "OpenResty settings", "OpenResty ayarları";
    openresty_reload_note: "Saved settings are tested first and applied with a reload; open connections are kept.", "Kaydedilen ayarlar önce sınanır ve yeniden yükleme ile uygulanır; açık bağlantılar kesilmez.";
    openresty_body: "Default upload limit (MB)", "Varsayılan yükleme sınırı (MB)";
    openresty_body_hint: "Each site sets its own limit from its PHP settings; this one applies where none is set.", "Her site kendi sınırını PHP ayarlarından alır; bu değer sınır tanımlanmayan yerlerde geçerlidir.";
    openresty_gzip: "Compress text responses (gzip)", "Metin yanıtlarını sıkıştır (gzip)";
    openresty_keepalive: "Keep-alive timeout (seconds)", "Keep-alive zaman aşımı (saniye)";
    openresty_keepalive_hint: "0 closes every connection after its response.", "0 her yanıttan sonra bağlantıyı kapatır.";
    openresty_workers: "Connections per worker", "İşçi başına bağlantı";
    settings_save: "Save settings", "Ayarları kaydet";
    settings_reset: "Back to defaults", "Varsayılanlara dön";
    php_group_general: "General", "Genel";
    php_group_opcache: "OPcache", "OPcache";
    php_group_session: "Session", "Oturum";
    php_fields_title: "Fine settings", "İnce ayarlar";
    php_fields_hint: "Each field sets one directive of this PHP version; leave it empty to keep PHP's own value. The other overrides stay as they are.", "Her alan bu PHP sürümünün tek bir yönergesini ayarlar; boş bırakırsanız PHP'nin kendi değeri geçerli olur. Diğer geçersiz kılmalar olduğu gibi kalır.";
    php_fields_save: "Save fine settings", "İnce ayarları kaydet";
    php_size_hint: "A size such as 256M", "256M gibi bir boyut";
    tweak_title: "Advanced settings", "Gelişmiş ayarlar";
    tweak_hint: "Leave a field empty to keep the service's own value. Only the settings listed here can be set; each is checked against its range before the service sees it.", "Alanı boş bırakırsanız servisin kendi değeri geçerli olur. Yalnızca burada listelenen ayarlar yapılabilir; her biri servise gitmeden önce aralığına karşı denetlenir.";
    tweak_default: "Default", "Varsayılan";
    tweak_service_default: "Service default", "Servis varsayılanı";
    tweak_on: "On", "Açık";
    tweak_off: "Off", "Kapalı";
    tweak_save: "Save advanced settings", "Gelişmiş ayarları kaydet";
    tweak_reset: "Clear advanced settings", "Gelişmiş ayarları temizle";
    tweak_reset_confirm: "Clear every advanced setting and go back to the service's own values?", "Tüm gelişmiş ayarlar temizlenip servisin kendi değerlerine dönülsün mü?";
    tweak_group_connections: "Connections", "Bağlantılar";
    tweak_group_memory: "Memory", "Bellek";
    tweak_group_storage: "Storage", "Depolama";
    tweak_group_timeouts: "Timeouts", "Zaman aşımları";
    tweak_group_performance: "Performance", "Performans";
    tweak_group_logging: "Logging", "Günlükleme";
    tweak_group_security: "Security", "Güvenlik";
    settings_reset_confirm: "Go back to the default settings?", "Varsayılan ayarlara dönülsün mü?";
    actions: "Actions", "İşlemler";
    start: "Start", "Başlat";
    stop: "Stop", "Durdur";
    reload: "Reload", "Yeniden yükle";
    terminate: "Terminate", "Sonlandır";
    filter_cages: "Site cages", "Site kafesleri";
    new_password_optional: "New password for this account (empty keeps it)", "Bu hesap için yeni parola (boşsa değişmez)";
    firewall: "Firewall (nftables)", "Güvenlik duvarı (nftables)";
    firewall_hint: "When on, incoming connections are refused except to the ports below. SSH and the web can never be closed here.", "Açıkken aşağıdaki portlar dışındaki gelen bağlantılar reddedilir. SSH ve web portları buradan kapatılamaz.";
    fw_policy_title: "Protection level", "Koruma düzeyi";
    fw_policy_hint: "Pick a ready setup, or set every switch and rule yourself. SSH, 80 and 443 stay open whatever you choose, and the rules you added stay when you change the level.", "Hazır bir düzen seçin ya da tüm anahtar ve kuralları kendiniz ayarlayın. Hangisini seçerseniz seçin SSH, 80 ve 443 açık kalır; eklediğiniz kurallar düzeyi değiştirince silinmez.";
    fw_preset_basic: "Basic", "Temel";
    fw_preset_basic_hint: "Only SSH, the web and the ports you open are reachable. Nothing else is limited.", "Yalnızca SSH, web ve sizin açtığınız portlara erişilir. Başka bir sınırlama yoktur.";
    fw_preset_medium: "Medium", "Orta";
    fw_preset_medium_hint: "Pings are rate limited, SYN floods are cut and each address may open only a few new SSH connections a minute.", "Ping hız sınırlıdır, SYN seli kesilir, her adres dakikada yalnızca birkaç yeni SSH bağlantısı açabilir.";
    fw_preset_maximum: "Maximum", "Azami";
    fw_preset_maximum_hint: "Pings are dropped, SYN floods and SSH attempts are cut hard and dropped packets are logged.", "Ping düşürülür, SYN seli ve SSH denemeleri sert kesilir, düşürülen paketler günlüğe yazılır.";
    fw_preset_custom: "Custom", "Özel";
    fw_preset_current: "In use", "Kullanımda";
    fw_preset_apply: "Use this level", "Bu düzeyi kullan";
    fw_custom_title: "Custom switches", "Özel anahtarlar";
    fw_ping: "Ping (ICMP echo)", "Ping (ICMP echo)";
    fw_ping_allow: "Answer", "Yanıtla";
    fw_ping_limit: "Rate limit", "Hız sınırla";
    fw_ping_block: "Drop", "Düşür";
    fw_ping_rate: "Pings per second", "Saniyede ping";
    fw_syn: "SYN flood protection", "SYN seli koruması";
    fw_syn_rate: "New connections per second", "Saniyede yeni bağlantı";
    fw_ssh_limit: "Limit new SSH connections per address", "Adres başına yeni SSH bağlantısını sınırla";
    fw_ssh_rate: "New SSH connections per minute", "Dakikada yeni SSH bağlantısı";
    fw_log: "Log dropped packets (5 a minute at most)", "Düşürülen paketleri günlüğe yaz (dakikada en fazla 5)";
    fw_save: "Save switches", "Anahtarları kaydet";
    fw_rules_title: "Rules", "Kurallar";
    fw_rules_hint: "An allow opens ports, for everybody or for one address or network. A deny shuts one address or network out; it needs a source and is checked before anything else. SSH and the web stay open for everyone else.", "İzin kuralı portları herkese ya da tek bir adres/ağa açar. Engel kuralı bir adres ya da ağı dışarıda bırakır; kaynak gerektirir ve her şeyden önce denetlenir. SSH ve web diğer herkese açık kalır.";
    fw_action: "Action", "İşlem";
    fw_allow: "Allow", "İzin ver";
    fw_deny: "Deny", "Engelle";
    fw_ports: "Ports", "Portlar";
    fw_ports_hint: "8080 or 8000-8100; empty on a deny means every port", "8080 ya da 8000-8100; engelde boş bırakmak tüm portlar demektir";
    fw_source: "Source", "Kaynak";
    fw_source_hint: "203.0.113.7 or 203.0.113.0/24; empty on an allow means everybody", "203.0.113.7 ya da 203.0.113.0/24; izinde boş bırakmak herkes demektir";
    fw_rate: "New per minute", "Dakikada yeni";
    fw_note: "Note", "Not";
    fw_add_rule: "Add rule", "Kural ekle";
    fw_delete_rule: "Delete", "Sil";
    fw_no_rules: "No rules yet.", "Henüz kural yok.";
    fw_any: "any", "hepsi";
    always_open: "always open", "her zaman açık";
    close_port: "Close", "Kapat";
    open_port: "Open port", "Port aç";
    protocol: "Protocol", "Protokol";
    nft_missing: "nftables is not installed on this server.", "Bu sunucuda nftables kurulu değil.";
    crowdsec_missing: "CrowdSec is not installed on this server.", "Bu sunucuda CrowdSec kurulu değil.";
    cs_settings_title: "CrowdSec settings", "CrowdSec ayarları";
    cs_settings_hint: "How long a detected address stays banned, which logs CrowdSec reads and which detection packages it runs. Loopback is never banned.", "Tespit edilen adresin ne kadar süre engelli kalacağı, CrowdSec'in hangi günlükleri okuyacağı ve hangi tespit paketlerinin çalışacağı. Loopback hiçbir zaman engellenmez.";
    cs_ban_hours: "Ban duration (hours)", "Engel süresi (saat)";
    cs_watch_ssh: "Watch SSH logins (journal)", "SSH girişlerini izle (journal)";
    cs_watch_web: "Watch the sites' web logs", "Sitelerin web günlüklerini izle";
    cs_collections: "Detection packages", "Tespit paketleri";
    cs_col_linux: "Linux base: system log parsers", "Linux tabanı: sistem günlüğü çözümleyicileri";
    cs_col_sshd: "SSH: brute force and probing", "SSH: kaba kuvvet ve tarama";
    cs_col_nginx: "OpenResty: web log parsers", "OpenResty: web günlüğü çözümleyicileri";
    cs_col_base_http: "Web: scans, bad bots, crawlers", "Web: tarama, kötü botlar, tarayıcılar";
    cs_col_http_cve: "Web: known vulnerability exploits", "Web: bilinen açık istismarları";
    cs_col_good_actors: "Never ban well-known good crawlers", "Bilinen iyi tarayıcıları asla engelleme";
    cs_whitelist: "Never ban these networks", "Bu ağları asla engelleme";
    cs_whitelist_hint: "One address or network per line, for example your office. At most 50.", "Satır başına bir adres ya da ağ, örneğin ofisiniz. En çok 50.";
    cs_save: "Save CrowdSec settings", "CrowdSec ayarlarını kaydet";
    cs_ban_title: "Ban an address by hand", "Elle adres engelle";
    cs_ban_address: "Address or network", "Adres veya ağ";
    cs_ban_button: "Ban", "Engelle";
    no_bans: "No address is banned.", "Engellenen adres yok.";
    unban: "Lift ban", "Engeli kaldır";
    audit_log: "Audit log", "Denetim kayıtları";
    job_history: "Background tasks", "Arka plan işleri";
    no_events: "Nothing yet.", "Henüz kayıt yok.";
    when: "When (UTC)", "Zaman (UTC)";
    event: "Event", "Olay";
    detail: "Detail", "Ayrıntı";
    result: "Result", "Sonuç";
    succeeded: "Done", "Başarılı";
    server_identity: "Server identity", "Sunucu kimliği";
    change: "Change", "Değiştir";
    panel_access: "Panel access and hostname TLS", "Panel erişimi ve alan adı SSL";
    panel_access_hint: "The panel always listens on 127.0.0.1. With a domain it is also served over HTTPS on port 443. After changing the port, open the panel (and any SSH tunnel) on the new one.", "Panel her zaman 127.0.0.1 üzerinde dinler. Alan adı verilirse 443 portundan HTTPS ile de yayınlanır. Portu değiştirince paneli (ve SSH tünelini) yeni porttan açın.";
    panel_domain: "Panel domain (empty: loopback only)", "Panel alan adı (boşsa yalnızca yerel)";
    certificate: "Certificate", "Sertifika";
    cert_self_signed: "Self-signed (browsers warn)", "Kendinden imzalı (tarayıcı uyarır)";
    cert_provided: "Paste my own", "Kendi sertifikamı yapıştıracağım";
    cert_keep: "Keep the installed one", "Kurulu olanı koru";
    cert_chain: "Certificate chain (PEM)", "Sertifika zinciri (PEM)";
    cert_key: "Private key (PEM)", "Özel anahtar (PEM)";
    saved: "saved", "kayıtlı";
    not_set: "not set", "ayarlı değil";
    api_token: "API token", "API anahtarı (token)";
    cloudflare_hint: "Create a token with Zone: Read, DNS: Edit and SSL and Certificates: Edit for your zones. It is checked with Cloudflare, stored encrypted and never shown again. It is yours alone: no other account can use it.", "Bölgeleriniz için Zone: Read, DNS: Edit ve SSL and Certificates: Edit izinli bir token oluşturun. Cloudflare ile doğrulanır, şifreli saklanır ve bir daha gösterilmez. Yalnızca size aittir: başka hiçbir hesap kullanamaz.";
    cloudflare_account: "Cloudflare account", "Cloudflare hesabı";
    verify_and_save: "Verify and save", "Doğrula ve kaydet";
    notifications: "Notifications", "Bildirimler";
    notifications_hint: "A message is sent when a task fails, a service stops or the disk fills up.", "Bir iş başarısız olunca, bir servis durunca veya disk dolunca mesaj gönderilir.";
    email: "Email", "E-posta";
    mail_server: "SMTP server", "SMTP sunucusu";
    mail_port: "SMTP port", "SMTP portu";
    mail_user: "SMTP username", "SMTP kullanıcı adı";
    mail_password: "SMTP password", "SMTP parolası";
    mail_from: "From address", "Gönderen adresi";
    mail_to: "To address", "Alıcı adresi";
    system_events: "System events", "Sistem olayları";
    mark_all_read: "Mark all as read", "Tümünü okundu işaretle";
    event_solved: "solved", "çözüldü";
    event_mark_solved: "Mark as solved", "Çözüldü olarak işaretle";
    event_mark_solved_hint: "Earlier warnings like this one turn grey. If it happens again it shows as a new problem.", "Buna benzer önceki uyarılar soluklaşır. Yeniden olursa yeni sorun olarak görünür.";
    unread_notifications: "Unread notifications", "Okunmamış bildirimler";
    severity: "Severity", "Önem";
    severity_info: "Info", "Bilgi";
    severity_warning: "Warning", "Uyarı";
    severity_critical: "Critical", "Kritik";
    source: "Source", "Kaynak";
    send_test: "Send test", "Test gönder";
    error_gone: "It is no longer there.", "Artık mevcut değil.";
    error_refused: "That is not allowed.", "Bu işleme izin verilmiyor.";
    error_taken: "The port, name or rule is already in use.", "Port, ad ya da kural zaten kullanımda.";
    ssl_title: "Certificate", "Sertifika";
    ssl_none: "This site has no certificate and is served over HTTP only.", "Bu sitenin sertifikası yok; yalnızca HTTP ile sunuluyor.";
    ssl_source: "Source", "Kaynak";
    ssl_source_origin: "Cloudflare Origin CA (trusted by Cloudflare only)", "Cloudflare Origin CA (yalnızca Cloudflare güvenir)";
    ssl_cf_proxied: "Behind Cloudflare's proxy", "Cloudflare proxy'sinin arkasında";
    ssl_cf_not_proxied: "Not proxied", "Proxy kapalı";
    ssl_cf_intro: "Cloudflare encrypts traffic to visitors. The mode decides how it talks to this server.", "Cloudflare ziyaretçilerle trafiği şifreler. Mod, bu sunucuyla nasıl konuşacağını belirler.";
    ssl_cf_mode: "Encryption mode", "Şifreleme modu";
    ssl_cf_mode_hint: "Full needs any certificate on the server; Full (strict) needs a valid one, such as an Origin CA certificate.", "Full sunucuda herhangi bir sertifika ister; Full (strict) geçerli bir sertifika ister (örneğin Origin CA sertifikası).";
    ssl_cf_weak: "The zone is set to a mode that sends traffic to this server unencrypted. Choose Full or Full (strict).", "Bölge, trafiği bu sunucuya şifresiz gönderen bir modda. Full ya da Full (strict) seçin.";
    ssl_origin_validity: "Origin CA certificate", "Origin CA sertifikası";
    ssl_origin_hint: "A new key is made on this server; Cloudflare signs it for the domain and its subdomains. Browsers do not trust it: use it behind the proxy with Full (strict).", "Anahtar bu sunucuda üretilir; Cloudflare alan adı ve alt adları için imzalar. Tarayıcılar güvenmez: proxy arkasında Full (strict) ile kullanın.";
    ssl_years15: "15 years", "15 yıl";
    ssl_year1: "1 year", "1 yıl";
    ssl_days90: "90 days", "90 gün";
    ssl_origin_issue: "Issue and install", "Oluştur ve yükle";
    ssl_source_manual: "Own certificate", "Kendi sertifikanız";
    ssl_state_valid: "Valid", "Geçerli";
    ssl_state_soon: "Expires soon", "Yakında bitiyor";
    ssl_state_expired: "Expired", "Süresi doldu";
    ssl_issuer: "Issuer", "Veren";
    ssl_fingerprint: "SHA-256 fingerprint", "SHA-256 parmak izi";
    ssl_valid_from: "Valid from", "Başlangıç";
    ssl_valid_until: "Valid until", "Bitiş";
    ssl_days_left: "days left", "gün kaldı";
    ssl_force: "Redirect HTTP to HTTPS", "HTTP isteklerini HTTPS'e yönlendir";
    ssl_force_hint: "Every plain request is answered with a permanent redirect to the secure address.", "Düz her istek güvenli adrese kalıcı yönlendirmeyle yanıtlanır.";
    ssl_install_title: "Install your own certificate", "Kendi sertifikanızı yükleyin";
    ssl_chain: "Certificate and chain (PEM)", "Sertifika ve zincir (PEM)";
    ssl_chain_hint: "The certificate of this site first, then the intermediate certificates.", "Önce bu sitenin sertifikası, ardından ara sertifikalar.";
    ssl_key: "Private key (PEM)", "Özel anahtar (PEM)";
    ssl_key_hint: "Without a passphrase. Checked against the certificate, stored encrypted and never shown again.", "Parolasız olmalı. Sertifikayla eşleştiği denetlenir, şifreli saklanır ve bir daha gösterilmez.";
    ssl_install: "Check and install", "Denetle ve yükle";
    ssl_remove: "Remove the certificate", "Sertifikayı kaldır";
    ssl_remove_confirm: "Remove the certificate? The site is served over HTTP only afterwards.", "Sertifika kaldırılsın mı? Sonrasında site yalnızca HTTP ile sunulur.";
    ssl_source_letsencrypt: "Let's Encrypt (renewed automatically)", "Let's Encrypt (otomatik yenilenir)";
    le_renews: "Renews itself", "Kendiliğinden yenilenir";
    le_intro: "A free certificate that browsers trust. It is renewed by the server 30 days before it ends.", "Tarayıcıların güvendiği ücretsiz bir sertifika. Bitmeden 30 gün önce sunucu tarafından yenilenir.";
    le_no_email: "Add your e-mail address to your account first: Let's Encrypt uses it as the contact of your certificates.", "Önce hesabınıza e-posta adresinizi ekleyin: Let's Encrypt sertifikalarınızın iletişim adresi olarak bunu kullanır.";
    le_names: "Names", "Adlar";
    le_proof: "How the domain is proven", "Alan adı nasıl kanıtlanır";
    le_method_http: "A file on port 80 (HTTP)", "80. portta bir dosya (HTTP)";
    le_method_dns: "A DNS record in my Cloudflare account", "Cloudflare hesabımda bir DNS kaydı";
    le_method_hint: "The DNS method needs your own Cloudflare account and is the only way to get a wildcard.", "DNS yöntemi kendi Cloudflare hesabınızı ister ve joker (wildcard) sertifikanın tek yoludur.";
    le_www: "Include www", "www'yu da ekle";
    le_wildcard: "Wildcard (all subdomains, DNS only)", "Joker (tüm alt alan adları, yalnızca DNS)";
    le_issue: "Get the certificate", "Sertifikayı al";
    vh_presets: "Ready-made settings", "Hazır ayarlar";
    vh_presets_intro: "Switch on what you need. The panel writes the matching lines into the vhost for you, in the right place, and checks them before they go live. Nothing here can break the vhost.", "İhtiyacınız olanı açın. Panel ilgili satırları vhost içine sizin yerinize, doğru yere yazar ve yayına girmeden önce denetler. Buradan yapılan hiçbir şey vhost dosyasını bozamaz.";
    vh_group_security: "Security", "Güvenlik";
    vh_group_speed: "Speed", "Hız";
    vh_permissions: "Switch off camera, microphone and location", "Kamera, mikrofon ve konumu kapat";
    vh_permissions_hint: "Tells browsers that no page of this site may use the camera, the microphone, the location or payment requests. Good for sites that never need them; it also stops a hacked script from asking.", "Tarayıcılara bu sitenin hiçbir sayfasının kamera, mikrofon, konum veya ödeme isteği kullanamayacağını söyler. Bunlara hiç ihtiyaç duymayan siteler için iyidir; ele geçirilmiş bir betiğin izin istemesini de önler.";
    vh_strict_404: "Unknown addresses answer 404", "Olmayan adresler 404 döndürsün";
    vh_strict_404_hint: "By default an address with no file shows the home page (status 200), which suits Laravel-style sites. For a plain PHP site that makes search engines see endless duplicate pages and hides broken links. Switch this on to answer a real 404 instead. PHP files still run as usual.", "Varsayılan olarak dosyası olmayan bir adres ana sayfayı gösterir (durum 200); bu, Laravel tarzı siteler için uygundur. Düz bir PHP sitesinde ise arama motorları sonsuz kopya sayfa görür ve bozuk bağlantılar saklanır. Bunun yerine gerçek 404 döndürmek için açın. PHP dosyaları yine olağan şekilde çalışır.";
    vh_limit_methods: "Answer only the usual request methods", "Yalnızca olağan istek yöntemlerine yanıt ver";
    vh_limit_methods_hint: "Requests that use unusual methods (TRACE, CONNECT and the like) are refused. Normal pages, forms and APIs keep working.", "TRACE, CONNECT gibi olağan dışı yöntemlerle gelen istekler reddedilir. Normal sayfalar, formlar ve API'ler çalışmaya devam eder.";
    vh_block_bots: "Refuse crawlers that only use up traffic", "Yalnızca trafik tüketen tarayıcı botları engelle";
    vh_block_bots_hint: "Some SEO tools and scrapers (Semrush, Ahrefs, MJ12, Bytespider and others) visit sites thousands of times and bring no visitors. They get a 403. Google and Bing are not touched.", "Bazı SEO araçları ve veri toplayıcılar (Semrush, Ahrefs, MJ12, Bytespider vb.) siteleri binlerce kez ziyaret eder ve ziyaretçi getirmez. Bunlara 403 yanıtı verilir. Google ve Bing'e dokunulmaz.";
    vh_hotlink: "Do not let other sites show your images", "Başka sitelerin resimlerinizi göstermesini engelle";
    vh_hotlink_hint: "When another site puts your image on its page, your server pays for the traffic. Such requests get a 403. Visitors of your own site, search engines and requests without a referrer still see the images.", "Başka bir site resminizi kendi sayfasına koyduğunda trafiğin bedelini sizin sunucunuz öder. Bu istekler 403 alır. Kendi ziyaretçileriniz, arama motorları ve yönlendirici bilgisi olmayan istekler resimleri görmeye devam eder.";
    vh_gzip: "Compress text answers", "Metin yanıtlarını sıkıştır";
    vh_gzip_hint: "Pages, styles, scripts and JSON are sent compressed, which is usually three to five times smaller. Pages load faster and use less traffic. Costs a little processor time.", "Sayfalar, stiller, betikler ve JSON sıkıştırılarak gönderilir; genellikle üç beş kat küçülür. Sayfalar daha hızlı açılır ve daha az trafik harcanır. Çok az işlemci zamanı gerektirir.";
    vh_asset_cache: "Let browsers keep images, styles and scripts for a month", "Tarayıcılar resim, stil ve betikleri bir ay saklasın";
    vh_asset_cache_hint: "Returning visitors do not download the same files again. If you change a style or script and nothing seems to change, add a version to its name (style.css?v=2) or clear the browser cache.", "Tekrar gelen ziyaretçiler aynı dosyaları yeniden indirmez. Bir stil veya betiği değiştirip bir şey değişmiyorsa adının sonuna sürüm ekleyin (style.css?v=2) veya tarayıcı önbelleğini temizleyin.";
    vh_assets_na: "Not available for proxy sites and sites behind Varnish.", "Proxy siteleri ve Varnish arkasındaki siteler için kullanılamaz.";
    vh_rules: "Folders and files", "Klasörler ve dosyalar";
    vh_rules_intro: "Hide a folder, block a file, put a password on a folder or send a page somewhere else, without touching the vhost file. Each rule is checked and written for you.", "Vhost dosyasına dokunmadan bir klasörü gizleyin, bir dosyaya erişimi kapatın, klasöre parola koyun veya bir sayfayı başka yere yönlendirin. Her kural sizin yerinize denetlenir ve yazılır.";
    vh_rules_none: "No rules yet.", "Henüz kural yok.";
    vh_path: "Folder or file", "Klasör veya dosya";
    vh_path_hint: "The place inside the site, starting from its web root, for example /uploads/private or /backup.zip. Letters, digits and . _ - ~ / only.", "Sitenin içinde, web kök klasöründen başlayan yer; örneğin /uploads/private veya /backup.zip. Yalnızca harf, rakam ve . _ - ~ / kullanılabilir.";
    vh_kind_hide: "Hide a folder", "Klasörü gizle";
    vh_kind_hide_hint: "Visitors get a 404, as if the folder did not exist. Files in it are still there for your own scripts. Use it for folders that nobody should open from the web.", "Ziyaretçiler 404 alır; sanki klasör yokmuş gibi. İçindeki dosyalar sizin kendi betikleriniz için yerinde durur. Web'den kimsenin açmaması gereken klasörler için kullanın.";
    vh_kind_deny: "Block a file", "Dosyaya erişimi kapat";
    vh_kind_deny_hint: "Visitors get a 403 for this one file, for example a backup or a log you forgot on the server.", "Bu tek dosya için ziyaretçiler 403 alır; örneğin sunucuda unuttuğunuz bir yedek veya log dosyası.";
    vh_kind_protect: "Password-protect a folder", "Klasöre parola koy";
    vh_kind_protect_hint: "Opening the folder, and everything in it, asks for this user name and password. PHP files in it are covered too. Use it for an admin area, a staging copy or private downloads.", "Klasörü ve içindekileri açmak bu kullanıcı adını ve parolayı ister. İçindeki PHP dosyaları da kapsanır. Yönetim alanı, deneme kopyası veya özel indirmeler için kullanın.";
    vh_kind_ip: "Open a folder only to one address", "Klasörü yalnızca tek adrese aç";
    vh_kind_ip_hint: "Only visitors from this IP address or network may open the folder; everyone else gets a 403. Several rules for the same folder add up. Watch out: if your address changes, you are locked out until you remove the rule.", "Klasörü yalnızca bu IP adresinden veya ağdan gelenler açabilir; diğerleri 403 alır. Aynı klasör için birden çok kural birbirine eklenir. Dikkat: adresiniz değişirse kural silinene kadar siz de giremezsiniz.";
    vh_kind_redirect: "Redirect a page or file", "Sayfayı veya dosyayı yönlendir";
    vh_kind_redirect_hint: "Visitors of this exact address are sent to another one. 301 is permanent (search engines move to the new address), 302 is temporary.", "Bu tam adrese gelenler başka bir adrese gönderilir. 301 kalıcıdır (arama motorları yeni adrese geçer), 302 geçicidir.";
    vh_user: "User name", "Kullanıcı adı";
    vh_address: "IP address or network", "IP adresi veya ağ";
    vh_target: "Send them to", "Gönderilecek adres";
    vh_target_hint: "A path of this site (/new-page) or a full address (https://example.com/page).", "Bu sitenin bir yolu (/yeni-sayfa) veya tam bir adres (https://ornek.com/sayfa).";
    vh_code_301: "301 permanent", "301 kalıcı";
    vh_code_302: "302 temporary", "302 geçici";
    vh_add_rule: "Add rule", "Kuralı ekle";
    vh_remove_confirm: "Remove this rule? The folder or file goes back to how it was.", "Bu kural kaldırılsın mı? Klasör veya dosya eski haline döner.";
    vh_what: "Rule", "Kural";
    vh_sitewide_auth: "A password already protects the whole site (Security tab), so a password on a single folder is not needed.", "Tüm siteyi zaten bir parola koruyor (Güvenlik sekmesi); bu yüzden tek bir klasöre parola gerekmez.";
    vh_raw_title: "Edit the vhost file by hand", "Vhost dosyasını elle düzenle";
    vh_raw_hint: "Only if the settings above are not enough. A mistake here can take the site down; the panel checks the file before it goes live.", "Yalnızca yukarıdaki ayarlar yetmiyorsa. Buradaki bir hata siteyi çökertebilir; panel dosyayı yayına girmeden önce denetler.";
    le_progress_title: "Getting the certificate", "Sertifika alınıyor";
    le_progress_done: "The certificate is installed.", "Sertifika kuruldu.";
    le_progress_failed: "The certificate could not be issued.", "Sertifika alınamadı.";
    le_stage_preparing: "Checking your account and the domain", "Hesabınız ve alan adı denetleniyor";
    le_stage_vhost: "Opening the site for the check on port 80", "Doğrulama için site 80 numaralı portta hazırlanıyor";
    le_stage_account: "Signing in to Let's Encrypt", "Let's Encrypt hesabına giriliyor";
    le_stage_order: "Placing the order", "Sertifika siparişi veriliyor";
    le_stage_proving: "Proving that the domain is yours", "Alan adının size ait olduğu doğrulanıyor";
    le_stage_issuing: "Letting Let's Encrypt sign the certificate", "Let's Encrypt sertifikayı imzalıyor";
    le_stage_installing: "Installing it and reloading the web server", "Kuruluyor ve web sunucusu yeniden yükleniyor";
    le_stage_done: "Done", "Tamamlandı";
    ssl_cf_edge: "While the orange cloud is on, visitors are served Cloudflare's own certificate, which Cloudflare gets from Let's Encrypt or Google. The certificate on this server is only used between Cloudflare and the server. So seeing Let's Encrypt in the browser does not mean this one is not in use.", "Turuncu bulut açıkken ziyaretçilere Cloudflare'ın kendi sertifikası sunulur; Cloudflare bunu Let's Encrypt veya Google'dan alır. Bu sunucudaki sertifika yalnızca Cloudflare ile sunucu arasında kullanılır. Yani tarayıcıda Let's Encrypt görünmesi, buradaki sertifikanın kullanılmadığı anlamına gelmez.";
    error_acme_challenge_proxy: "Let's Encrypt could not reach this server through Cloudflare's proxy. Connect your Cloudflare account on the Account page so the DNS proof is used, or switch the orange cloud off for a minute and try again.", "Let's Encrypt bu sunucuya Cloudflare proxy'si üzerinden ulaşamadı. DNS ile doğrulanması için Hesap sayfasından Cloudflare hesabınızı bağlayın, ya da turuncu bulutu bir dakikalığına kapatıp yeniden deneyin.";
    le_last_try: "Last try", "Son deneme";
    le_try_ok: "renewed", "yenilendi";
    le_try_failed: "failed, it is tried again", "başarısız, yeniden denenecek";
    le_proxy_hint: "This domain is behind Cloudflare's proxy. Choose Full (strict) below, so Cloudflare checks this certificate.", "Bu alan adı Cloudflare proxy'sinin arkasında. Cloudflare'ın bu sertifikayı denetlemesi için aşağıdan Full (strict) seçin.";
    le_staging_on: "Test mode is on: Let's Encrypt's test servers are used and browsers do not trust what they issue.", "Test kipi açık: Let's Encrypt'in deneme sunucuları kullanılıyor ve verdikleri sertifikalara tarayıcılar güvenmez.";
    email_user_hint: "Let's Encrypt writes to this address about your certificates.", "Let's Encrypt sertifikalarınızla ilgili bu adrese yazar.";
    ftp_title: "FTP server", "FTP sunucusu";
    ftp_on: "On", "Açık";
    ftp_off: "Off", "Kapalı";
    ftp_text: "Plain FTP for programs such as FileZilla that cannot use SFTP. Every account is shut into one folder of its own site. SFTP with a key stays the safer way and is always on.", "FileZilla gibi SFTP kullanamayan programlar için düz FTP. Her hesap yalnızca kendi sitesinin seçtiği klasörüne kapatılır. Anahtarlı SFTP daha güvenli yoldur ve her zaman açıktır.";
    ftp_enable: "Run the FTP server", "FTP sunucusunu çalıştır";
    ftp_tls_hint: "Only encrypted connections (FTP over TLS) are accepted. The certificate is self-signed, so the FTP program asks you to trust it once.", "Yalnızca şifreli bağlantı (TLS üzerinden FTP) kabul edilir. Sertifika kendinden imzalıdır, FTP programı bir kez güvenmenizi ister.";
    ftp_ports: "Opens port 21 and the passive ports 40000-40049 in the firewall. Pure-FTPd must be installed (the installer does it).", "Güvenlik duvarında 21 ve pasif 40000-40049 portlarını açar. Pure-FTPd kurulu olmalıdır (kurulum betiği kurar).";
    ftp_site_title: "FTP accounts", "FTP hesapları";
    ftp_hint: "For programs that cannot use SFTP, such as FileZilla. Each account sees only the folder you choose.", "FileZilla gibi SFTP kullanamayan programlar içindir. Her hesap yalnızca seçtiğiniz klasörü görür.";
    ftp_user: "FTP user", "FTP kullanıcısı";
    ftp_user_hint: "Lowercase letters and digits, up to 16.", "Küçük harf ve rakam, en çok 16.";
    ftp_folder: "Folder", "Klasör";
    ftp_folder_hint: "Below the project folder. It is created if it is not there. Leave it empty for the whole project folder.", "Proje klasörünün altında. Yoksa oluşturulur. Boş bırakırsanız projenin tamamı olur.";
    ftp_password_hint: "At least 12 characters. Leave it empty and a strong one is made for you.", "En az 12 karakter. Boş bırakırsanız güçlü bir parola sizin için üretilir.";
    ftp_add: "Add an FTP account", "FTP hesabı ekle";
    ftp_create: "Add the account", "Hesabı ekle";
    ftp_new_password: "New password", "Yeni parola";
    ftp_new_password_confirm: "Make a new password? The old one stops working.", "Yeni parola üretilsin mi? Eskisi artık çalışmaz.";
    sftp_title: "SFTP (recommended)", "SFTP (önerilen)";
    ftp_renewed: "The password was changed.", "Parola değiştirildi.";
    ftp_encryption: "Encryption", "Şifreleme";
    ftp_explicit_tls: "Required: choose \"Require explicit FTP over TLS\"", "Zorunlu: \"Açık TLS üzerinden FTP gerektir\" seçeneğini seçin";
    ftp_passive: "Passive ports", "Pasif portlar";
    ftp_server_off: "The FTP server is off. Accounts are saved and start working when an administrator turns it on under Admin Area > Settings.", "FTP sunucusu kapalı. Hesaplar kaydedilir, yönetici Yönetim Alanı > Ayarlar'dan açınca çalışır.";
    ftp_delete_confirm: "Delete this FTP account? Its files stay in the site.", "Bu FTP hesabı silinsin mi? Dosyalar sitede kalır.";
    error_ftp_name: "The user name must be lowercase letters and digits and start with a letter.", "Kullanıcı adı küçük harf ve rakamdan oluşmalı, harfle başlamalı.";
    error_ftp_folder: "That folder is not allowed. Use plain names below the project folder, without dots at the start.", "Bu klasöre izin yok. Proje klasörünün altında, başında nokta olmayan düz adlar kullanın.";
    error_ftp_password: "An FTP password needs 12 to 128 characters, none of them control characters.", "FTP parolası 12 ile 128 karakter arasında olmalı ve denetim karakteri içermemeli.";
    error_ftp_limit: "A site can have at most 20 FTP accounts.", "Bir siteye en fazla 20 FTP hesabı eklenebilir.";
    error_item_limit: "This site has reached its limit. Remove one first.", "Bu sitede sınıra ulaşıldı. Önce birini silin.";
    error_ftp_taken: "That FTP user name is taken, or the site is not set up.", "Bu FTP kullanıcı adı alınmış ya da site kurulu değil.";
    error_ftp_failed: "The password could not be made. Try again.", "Parola üretilemedi. Yeniden deneyin.";
    acme_server_title: "Let's Encrypt server", "Let's Encrypt sunucusu";
    acme_staging: "Use the test servers", "Deneme sunucularını kullan";
    acme_staging_on: "Test mode", "Test kipi";
    acme_production: "Live", "Gerçek";
    acme_staging_hint: "Certificates from the test servers are not trusted by browsers. Use them to try the setup without hitting the limits of the real ones.", "Deneme sunucularının sertifikalarına tarayıcılar güvenmez. Gerçek sunucuların sınırlarına takılmadan kurulumu denemek içindir.";
    error_acme_no_email: "Add your e-mail address to your account first.", "Önce hesabınıza e-posta adresinizi ekleyin.";
    error_acme_challenge: "Let's Encrypt could not prove that this domain points to this server. Check its DNS and try again.", "Let's Encrypt bu alan adının bu sunucuya yöneldiğini doğrulayamadı. DNS kayıtlarını denetleyip yeniden deneyin.";
    error_acme_server: "Let's Encrypt could not be reached or refused the request. Try again later.", "Let's Encrypt'e ulaşılamadı ya da istek reddedildi. Daha sonra yeniden deneyin.";
    panel_le_title: "Let's Encrypt certificate for the panel", "Panel için Let's Encrypt sertifikası";
    panel_le_hint: "A free certificate that browsers trust, for the public name above. It is renewed by the server 30 days before it ends. Save the name first (with the self-signed option), then ask here.", "Yukarıdaki genel ad için tarayıcıların güvendiği ücretsiz bir sertifika. Bitmesine 30 gün kala sunucu kendiliğinden yeniler. Önce adı kaydedin (kendinden imzalı seçeneğiyle), sonra buradan isteyin.";
    panel_le_http: "HTTP-01: a file on port 80", "HTTP-01: 80. portta bir dosya";
    panel_le_dns: "DNS-01: a record in your own Cloudflare account", "DNS-01: kendi Cloudflare hesabınızda bir kayıt";
    panel_le_get: "Get the certificate", "Sertifikayı al";
    panel_le_active: "Let's Encrypt, renewed automatically", "Let's Encrypt, kendiliğinden yenilenir";
    panel_le_ends: "Ends", "Bitiş";
    panel_le_failed: "The last renewal failed:", "Son yenileme başarısız oldu:";
    panel_le_need_name: "Save a public name for the panel first.", "Önce panel için bir genel ad kaydedin.";
    panel_le_need_cloudflare: "DNS-01 needs your own Cloudflare token (Account → Cloudflare).", "DNS-01 için kendi Cloudflare token'ınız gerekir (Hesabım → Cloudflare).";
    error_acme_no_panel: "The panel has no public name yet. Save one first.", "Panelin henüz bir genel adı yok. Önce bir ad kaydedin.";
    error_acme_not_admin: "Only an administrator can get the panel's certificate.", "Panelin sertifikasını yalnızca yönetici alabilir.";
    error_acme_busy: "An order for this site is running or has just failed. Try again in a minute.", "Bu site için bir sipariş sürüyor ya da az önce başarısız oldu. Bir dakika sonra yeniden deneyin.";
    email_unverified: "Waiting for verification", "Doğrulama bekliyor";
    error_email_apex: "Email Routing works on a whole Cloudflare zone, so it is offered only for a domain that is a zone of its own, not for a subdomain.", "E-posta yönlendirme tüm Cloudflare bölgesi üzerinde çalışır; bu yüzden yalnızca kendi başına bir bölge olan alan adı için sunulur, alt alan adı için değil.";
    error_email_unverified: "That destination address has not been verified yet. Open the link in the message Cloudflare sent to it.", "Bu hedef adres henüz doğrulanmadı. Cloudflare'in ona gönderdiği iletideki bağlantıyı açın.";
    error_acme_method: "A wildcard needs the DNS method and your connected Cloudflare account.", "Joker sertifika DNS yöntemini ve bağlı Cloudflare hesabınızı gerektirir.";
    error_ssl_format: "That is not a PEM certificate chain and private key.", "Bu, PEM biçiminde bir sertifika zinciri ve özel anahtar değil.";
    error_ssl_encrypted: "The private key is protected by a passphrase. Remove the passphrase first.", "Özel anahtar parolayla korunuyor. Önce parolayı kaldırın.";
    error_ssl_key: "The private key does not belong to this certificate.", "Özel anahtar bu sertifikaya ait değil.";
    error_ssl_name: "The certificate is not valid for this site's domain.", "Sertifika bu sitenin alan adı için geçerli değil.";
    error_ssl_expired: "The certificate has expired.", "Sertifikanın süresi dolmuş.";
    error_ssl_early: "The certificate is not valid yet.", "Sertifika henüz geçerli değil.";
    error_ssl_config: "OpenResty did not accept the configuration with this certificate. Nothing changed.", "OpenResty bu sertifikayla yapılandırmayı kabul etmedi. Hiçbir şey değişmedi.";
    edit: "Edit", "Düzenle";
    dns_zone: "Zone", "Bölge";
    dns_points_here: "Points to this server", "Bu sunucuyu gösteriyor";
    dns_not_pointing: "Does not point to this server", "Bu sunucuyu göstermiyor";
    dns_sync: "Sync with Cloudflare", "Cloudflare ile eşitle";
    dns_connect_hint: "DNS records are managed in your own Cloudflare account. Connect it first:", "DNS kayıtları kendi Cloudflare hesabınızda yönetilir. Önce hesabınızı bağlayın:";
    dns_unavailable: "The records cannot be shown now.", "Kayıtlar şu an gösterilemiyor.";
    dns_type: "Type", "Tür";
    dns_name: "Name", "Ad";
    dns_name_hint: "@ for the domain itself, or a name such as www.", "Alan adının kendisi için @, ya da www gibi bir ad.";
    dns_content: "Content", "İçerik";
    dns_priority: "Priority", "Öncelik";
    dns_priority_hint: "MX only", "Yalnızca MX";
    dns_proxy: "Proxy", "Proxy";
    dns_proxied: "Proxied", "Proxy açık";
    dns_dns_only: "DNS only", "Yalnızca DNS";
    dns_proxy_hint: "Send traffic through Cloudflare (A, AAAA and CNAME only).", "Trafiği Cloudflare üzerinden geçir (yalnızca A, AAAA ve CNAME).";
    dns_delete_confirm: "Delete this record?", "Bu kayıt silinsin mi?";
    dns_none: "There are no records for this domain.", "Bu alan adı için kayıt yok.";
    dns_record: "Add or change a record", "Kayıt ekle ya da değiştir";
    dns_more: "SRV and CAA records are shown but are not edited here yet.", "SRV ve CAA kayıtları gösterilir ama henüz buradan düzenlenmez.";
    error_dns_no_token: "Connect your own Cloudflare account first.", "Önce kendi Cloudflare hesabınızı bağlayın.";
    error_dns_no_zone: "This domain is not in your Cloudflare account.", "Bu alan adı Cloudflare hesabınızda yok.";
    error_dns_invalid: "That record is not valid for this domain.", "Bu kayıt bu alan adı için geçerli değil.";
    error_dns_foreign: "That record does not belong to this site.", "Bu kayıt bu siteye ait değil.";
    error_dns_token: "Cloudflare did not accept your token. Connect it again.", "Cloudflare token'ınızı kabul etmedi. Yeniden bağlayın.";
    error_dns_permission: "Cloudflare knows this token but will not let it do this. It needs: Zone → Zone → Read, Zone → DNS → Edit, Zone → Email Routing Rules → Edit and Account → Email Routing Addresses → Edit (for this account), and if it is limited to IP addresses, this server's address (IPv4) must be on the list.", "Cloudflare bu token'ı tanıyor ama bu işleme izin vermiyor. Gerekenler: Zone → Zone → Read, Zone → DNS → Edit, Zone → Email Routing Rules → Edit ve Account → Email Routing Addresses → Edit (bu hesap için). Token IP adresiyle sınırlıysa bu sunucunun (IPv4) adresi listede olmalı.";
    error_dns_api: "Cloudflare refused the change or could not be reached.", "Cloudflare değişikliği reddetti ya da ulaşılamadı.";
    error_certificate: "The certificate or key is not usable for this name. Nothing changed.", "Sertifika ya da anahtar bu alan adı için kullanılamıyor. Hiçbir şey değişmedi.";
    error_php_config: "PHP rejected the proposed settings. The previous configuration remains active.", "PHP önerilen ayarları kabul etmedi. Önceki yapılandırma etkin kalmaya devam ediyor.";
    error_service_config: "The service did not accept the settings. The previous settings remain active.", "Servis ayarları kabul etmedi. Önceki ayarlar etkin kalmaya devam ediyor.";
    error_rejected: "The other service did not accept it. Check the value and the connection.", "Karşı servis kabul etmedi. Değeri ve bağlantıyı kontrol edin.";
    error_unsupported: "This server does not support that.", "Sunucu bunu desteklemiyor.";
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

/// Why a scheduled task was refused, in Turkish. The reasons are written in
/// English where they are checked; one without a line here is shown as it is.
const CRON_REASONS_TR: [(&str, &str); 29] = [
    (
        "the script must be a .php file",
        "betik bir .php dosyası (ya da artisan / console) olmalı",
    ),
    (
        "script paths are relative, with letters, digits, '.', '_' and '-'",
        "betik yolu görelidir; yalnızca harf, rakam, '.', '_' ve '-'",
    ),
    (
        "'..' is not allowed in a script path",
        "betik yolunda '..' kullanılamaz",
    ),
    (
        "that path is outside this site's project folder",
        "bu yol sitenin proje klasörünün dışında",
    ),
    (
        "only one command per line: no pipes, ';' or '&&'",
        "her satıra tek komut: boru, ';' veya '&&' olmaz",
    ),
    (
        "variables and command substitution are not supported",
        "değişkenler ve $( ) kullanılamaz",
    ),
    (
        "only PHP scripts and curl or wget requests can be scheduled",
        "yalnızca PHP betikleri ile curl veya wget istekleri zamanlanabilir",
    ),
    (
        "certificate checks cannot be turned off; remove that option",
        "sertifika denetimi kapatılamaz; bu seçeneği kaldırın",
    ),
    (
        "that curl or wget option is not supported",
        "bu curl veya wget seçeneği desteklenmiyor",
    ),
    (
        "the address must be http:// or https:// with a domain name",
        "adres http:// veya https:// ile başlayan bir alan adı olmalı",
    ),
    (
        "a header is written 'Name: value'",
        "başlık 'Ad: değer' biçiminde yazılır",
    ),
    (
        "only GET and POST requests are supported",
        "yalnızca GET ve POST istekleri desteklenir",
    ),
    (
        "arguments are up to 100 characters of letters, digits and . _ : / = @ , + -",
        "argümanlar en çok 100 karakter: harf, rakam ve . _ : / = @ , + -",
    ),
    (
        "arguments cannot contain blanks",
        "argümanların içinde boşluk olamaz",
    ),
    (
        "options of PHP itself (such as -d or -r) are not supported",
        "PHP'nin kendi seçenekleri (-d, -r gibi) desteklenmiyor",
    ),
    (
        "a schedule has five fields: minute hour day month weekday",
        "zamanlama beş alandır: dakika saat gün ay haftanın günü",
    ),
    (
        "day of month and weekday cannot both be set",
        "ayın günü ve haftanın günü birlikte verilemez",
    ),
    (
        "@reboot and other special times are not supported",
        "@reboot gibi özel zamanlar desteklenmiyor",
    ),
    ("the command is empty", "komut boş"),
    ("the command names no script", "komutta betik yok"),
    ("the command names no address", "komutta adres yok"),
    ("a quote is not closed", "kapatılmamış tırnak var"),
    ("minute must be 0-59", "dakika 0-59 olmalı"),
    ("hour must be 0-23", "saat 0-23 olmalı"),
    ("day of month must be 1-31", "ayın günü 1-31 olmalı"),
    ("month must be 1-12", "ay 1-12 olmalı"),
    ("weekday must be 0-7", "haftanın günü 0-7 olmalı"),
    (
        "that kind of task is not for this kind of site",
        "bu görev türü bu site türü için değil",
    ),
    ("at most 20 tasks at once", "en çok 20 görev"),
];

impl Texts {
    /// `reason` with the line of the pasted commands it is about; 0 for none.
    pub fn cron_at(&self, line: usize, reason: String) -> String {
        if line == 0 {
            return reason;
        }
        format!(
            "{}: {reason}",
            self.cron_line.replace("{}", &line.to_string())
        )
    }

    pub fn cron_reason(&self, reason: String) -> String {
        if self.code_tag != "tr" {
            return reason;
        }
        match CRON_REASONS_TR.iter().find(|(en, _)| reason.ends_with(en)) {
            Some((_, tr)) => format!("Zamanlanmış görev: {tr}"),
            None => reason,
        }
    }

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
            "purge_varnish" => self.job_purge,
            _ => self.job_other,
        }
    }

    pub fn action_name(&self, action: &ServiceAction) -> &'static str {
        match action {
            ServiceAction::Start => self.start,
            ServiceAction::Stop => self.stop,
            ServiceAction::Restart => self.restart,
            ServiceAction::Reload => self.reload,
        }
    }

    pub fn profile_name(&self, profile: &Profile) -> &'static str {
        match profile {
            Profile::LowRam => self.profile_low_ram,
            Profile::Balanced => self.profile_balanced,
            Profile::HighTraffic => self.profile_high_traffic,
        }
    }

    pub fn site_type_name(&self, kind: &SiteKind) -> &'static str {
        match kind {
            SiteKind::Php => self.site_type_php,
            SiteKind::Wordpress => self.site_type_wordpress,
            SiteKind::Static => self.site_type_static,
            SiteKind::Proxy(_) => self.site_type_proxy,
        }
    }

    pub fn framework_name(&self, framework: &Framework) -> &'static str {
        match framework {
            Framework::Generic => self.framework_generic,
            Framework::Cpalius => "CPalius",
            Framework::Whmcs => "WHMCS",
            Framework::Opencart => "OpenCart",
            Framework::Laravel => "Laravel",
            Framework::Symfony => "Symfony",
        }
    }

    /// What an order is doing, by the stage code of the daemon.
    pub fn le_stage(&self, code: &str) -> &'static str {
        match code {
            "vhost" => self.le_stage_vhost,
            "account" => self.le_stage_account,
            "order" => self.le_stage_order,
            "proving" => self.le_stage_proving,
            "issuing" => self.le_stage_issuing,
            "installing" => self.le_stage_installing,
            "done" => self.le_stage_done,
            _ => self.le_stage_preparing,
        }
    }

    /// Text of an `?error=` code. Unknown codes show nothing, so the address
    /// bar cannot put words on the page.
    pub fn error(&self, code: &str) -> Option<&'static str> {
        match code {
            "fix_exists" => Some(self.error_fix_exists),
            "fix_fstab" => Some(self.error_fix_fstab),
            "fix_unsupported" => Some(self.error_fix_unsupported),
            "exists" => Some(self.error_exists),
            "invalid" => Some(self.error_invalid),
            "invalid_key" => Some(self.error_invalid_key),
            "wordpress" => Some(self.error_wordpress),
            "wordpress_tls" => Some(self.error_wordpress_tls),
            "app_php" => Some(self.error_app_php),
            "manager_off" => Some(self.error_manager_off),
            "manager_tool" => Some(self.error_manager_tool),
            "manager_failed" => Some(self.error_manager_failed),
            "confirm" => Some(self.error_confirm),
            "password" => Some(self.error_password),
            "confirm_name" => Some(self.error_confirm_name),
            "not_installed" => Some(self.error_not_installed),
            "code" => Some(self.error_code),
            "limited" => Some(self.login_limited),
            "password_length" => Some(self.error_password_length),
            "self" => Some(self.error_self),
            "repeat" => Some(self.error_repeat),
            "last_admin" => Some(self.error_last_admin),
            "site_limit" => Some(self.error_site_limit),
            "limit" => Some(self.error_limit),
            "conflict" => Some(self.error_conflict),
            "cron_inactive" => Some(self.error_cron_inactive),
            "cron_limit" => Some(self.error_cron_limit),
            "php_busy" => Some(self.error_php_busy),
            "php_in_use" => Some(self.error_php_in_use),
            "backup_limit" => Some(self.error_backup_limit),
            "backup_place" => Some(self.error_backup_place),
            "backup_secret" => Some(self.error_backup_secret),
            "backup_range" => Some(self.error_backup_range),
            "backup_gone" => Some(self.error_backup_gone),
            "ftp_name" => Some(self.error_ftp_name),
            "ftp_folder" => Some(self.error_ftp_folder),
            "ftp_password" => Some(self.error_ftp_password),
            "ftp_limit" => Some(self.error_ftp_limit),
            "item_limit" => Some(self.error_item_limit),
            "ftp_taken" => Some(self.error_ftp_taken),
            "ftp_failed" => Some(self.error_ftp_failed),
            "daemon" => Some(self.error_daemon),
            "gone" => Some(self.error_gone),
            "refused" => Some(self.error_refused),
            "taken" => Some(self.error_taken),
            "certificate" => Some(self.error_certificate),
            "dns_no_token" => Some(self.error_dns_no_token),
            "dns_no_zone" => Some(self.error_dns_no_zone),
            "dns_invalid" => Some(self.error_dns_invalid),
            "dns_foreign" => Some(self.error_dns_foreign),
            "dns_token" => Some(self.error_dns_token),
            "dns_permission" => Some(self.error_dns_permission),
            "dns_api" => Some(self.error_dns_api),
            "email_apex" => Some(self.error_email_apex),
            "email_unverified" => Some(self.error_email_unverified),
            "ssl_format" => Some(self.error_ssl_format),
            "ssl_encrypted" => Some(self.error_ssl_encrypted),
            "ssl_key" => Some(self.error_ssl_key),
            "ssl_name" => Some(self.error_ssl_name),
            "ssl_expired" => Some(self.error_ssl_expired),
            "ssl_early" => Some(self.error_ssl_early),
            "ssl_config" => Some(self.error_ssl_config),
            "dns_not_here" => Some(self.error_dns_not_here),
            "acme_no_email" => Some(self.error_acme_no_email),
            "acme_challenge" => Some(self.error_acme_challenge),
            "acme_challenge_proxy" => Some(self.error_acme_challenge_proxy),
            "acme_server" => Some(self.error_acme_server),
            "acme_method" => Some(self.error_acme_method),
            "acme_no_panel" => Some(self.error_acme_no_panel),
            "acme_not_admin" => Some(self.error_acme_not_admin),
            "acme_busy" => Some(self.error_acme_busy),
            "php_config" => Some(self.error_php_config),
            "service_config" => Some(self.error_service_config),
            "rejected" => Some(self.error_rejected),
            "unsupported" => Some(self.error_unsupported),
            "short_password" => Some(self.error_short_password),
            _ => None,
        }
    }
}
