use super::*;

fn rules() -> VhostRules {
    VhostRules {
        domain: "app.example.com".into(),
        site_dir: "/home/cayci/htdocs/app.example.com".into(),
        home_dir: "/home/cayci".into(),
        log_dir: "/home/cayci/logs".into(),
        fpm_socket: "/run/acpalius/cayci/fpm.sock".into(),
    }
}

/// A valid vhost with `extra` added inside the server block.
fn with(extra: &str) -> String {
    format!(
        "server {{\n    listen 80;\n    listen [::]:80;\n    server_name app.example.com;\n    \
         root /home/cayci/htdocs/app.example.com/public;\n    \
         disable_symlinks if_not_owner from=/home/cayci;\n    {extra}\n}}\n"
    )
}

fn accepted(text: &str) {
    if let Err(error) = validate(text, &rules()) {
        panic!("refused: {error}\n{text}");
    }
}

fn refused(text: &str) {
    assert!(validate(text, &rules()).is_err(), "accepted:\n{text}");
}

#[test]
fn ordinary_site_configuration_is_accepted() {
    accepted(&with(""));
    accepted(&with(
        r#"
    index index.php index.html;
    access_log /home/cayci/logs/access.log;
    error_log /home/cayci/logs/error.log warn;
    client_max_body_size 64m;
    error_page 404 /404.html;
    add_header X-Frame-Options "SAMEORIGIN" always;
    # a comment with { braces } ; and semicolons
    location / { try_files $uri $uri/ /index.php?$query_string; }
    location ~ /\.(?!well-known/) { return 404; }
    location ~* \.(png|css)$ { expires 30d; }
    location /old/ { rewrite ^/old/(.*)$ /new/$1 permanent; }
    if ($request_method = TRACE) { return 405; }
    set $limit 10;
    location = /index.php {
        include fastcgi_params;
        fastcgi_param SCRIPT_FILENAME $realpath_root$fastcgi_script_name;
        fastcgi_param HTTP_PROXY "";
        fastcgi_read_timeout 90s;
        fastcgi_pass unix:/run/acpalius/cayci/fpm.sock;
    }
"#,
    ));
    // A second block, such as a redirect, is fine for the same name.
    accepted(&format!(
        "{}{}",
        with(""),
        with("location / { return 301 https://app.example.com$request_uri; }")
    ));
}

#[test]
fn anything_that_runs_code_or_leaves_the_server_block_is_refused() {
    for extra in [
        "content_by_lua_block { os.execute('id') }",
        "location / { access_by_lua_block { } }",
        "set_by_lua $x 'return 1';",
        "lua_package_path '/tmp/?.lua';",
        "perl_set $x 'sub { }';",
        "load_module modules/x.so;",
        "proxy_pass http://127.0.0.1:8870;",
        "location / { proxy_pass http://127.0.0.1:8870; }",
        "uwsgi_pass 127.0.0.1:1;",
        "grpc_pass 127.0.0.1:1;",
        "include /etc/passwd;",
        "include /home/cayci/htdocs/app.example.com/evil.conf;",
        "ssl_certificate_key /etc/shadow;",
        "auth_basic_user_file /etc/shadow;",
        "fastcgi_store on;",
        "client_body_temp_path /etc;",
        "alias /etc/;",
        "location /x { alias /etc/; }",
    ] {
        refused(&with(extra));
    }
    for outside in [
        "init_by_lua_block { os.execute('id') }",
        "user root;",
        "include /etc/passwd;",
        "upstream x { server 127.0.0.1:1; }",
        "lua_shared_dict x 1m;",
    ] {
        refused(&format!("{}{outside}\n", with("")));
        refused(&format!("{outside}\n{}", with("")));
    }
    refused(&format!("{}}}\nuser root;\n", with("")));
}

#[test]
fn a_block_cannot_be_closed_early_to_smuggle_directives() {
    for extra in [
        "add_header X \"}\"; } init_by_lua_block { } server {",
        "set $a ${b}; } user root; server {",
        "return 200 'a' ; } user root; server {",
        "location ~ ^/a{2} { return 404; }",
        "add_header X \"a\"b;",
        "add_header X \"unterminated;",
        "set $a b",
        "location / {",
    ] {
        refused(&with(extra));
    }
    // A brace inside a quoted or commented text opens nothing.
    accepted(&with("add_header X \"{;}\"; # } user root;"));
    accepted(&with("location ~ \"^/a{2}\" { return 404; }"));
    accepted(&with("set $a \"x${host}y\";"));
    // Unquoted `${` is where readings of nginx syntax differ, so it is refused.
    refused(&with("set $a x${host}y;"));
}

#[test]
fn a_site_can_only_name_and_serve_itself() {
    let base = with("");
    for (from, to) in [
        (
            "server_name app.example.com;",
            "server_name other.example.com;",
        ),
        (
            "server_name app.example.com;",
            "server_name app.example.com other.com;",
        ),
        ("server_name app.example.com;", "server_name _;"),
        ("server_name app.example.com;", ""),
        ("listen 80;", "listen 80 default_server;"),
        ("listen 80;", "listen 127.0.0.1:8870;"),
        ("listen 80;", "listen 443 ssl;"),
        (
            "root /home/cayci/htdocs/app.example.com/public;",
            "root /home/other/htdocs/app.example.com/public;",
        ),
        (
            "root /home/cayci/htdocs/app.example.com/public;",
            "root /home/cayci/htdocs/app.example.com/../..;",
        ),
        (
            "root /home/cayci/htdocs/app.example.com/public;",
            "root /home/cayci/htdocs/app.example.com/$arg_d;",
        ),
        (
            "root /home/cayci/htdocs/app.example.com/public;",
            "root /home/cayci/htdocsx/app.example.com;",
        ),
        ("root /home/cayci/htdocs/app.example.com/public;", "root /;"),
        ("root /home/cayci/htdocs/app.example.com/public;", ""),
        ("disable_symlinks if_not_owner from=/home/cayci;", ""),
        (
            "disable_symlinks if_not_owner from=/home/cayci;",
            "disable_symlinks off;",
        ),
        (
            "disable_symlinks if_not_owner from=/home/cayci;",
            "disable_symlinks if_not_owner from=$document_root;",
        ),
    ] {
        refused(&base.replace(from, to));
    }
    for extra in [
        "location /x { root /home/other/htdocs/app.example.com; }",
        "location /x { disable_symlinks off; }",
        "access_log /home/other/logs/access.log;",
        "access_log /etc/cron.d/x;",
        "error_log /etc/cron.d/x;",
        "location ~ \\.css$ { access_log off; }",
        "access_log /home/cayci/logs/access.log;\n    error_log /home/cayci/logs/../x.log;",
        "location ~ \\.php$ { fastcgi_pass unix:/run/acpalius/other/fpm.sock; }",
        "location ~ \\.php$ { fastcgi_pass 127.0.0.1:9000; }",
        "location ~ \\.php$ { fastcgi_pass $arg_backend; }",
    ] {
        refused(&with(extra));
    }
    refused("");
    refused("# nothing but a comment\n");
}

#[test]
fn errors_name_the_line() {
    let error = validate(&with("proxy_pass http://x;"), &rules()).unwrap_err();
    assert_eq!(error.line, 7);
    assert!(error.reason.contains("proxy_pass"), "{error}");
}

#[test]
fn a_dot_dot_is_refused_wherever_it_stands() {
    for extra in [
        "location / { try_files /../../../home/other/htdocs/secret.txt =404; }",
        "rewrite ^ /../../../home/other/htdocs/secret.txt break;",
        "location / { index ../../other/htdocs/index.php; }",
        "error_page 404 /..%2f;",
        "set $up \"..\";",
        "location /a/.. { return 404; }",
        "if ($uri ~ \"..\") { return 404; }",
    ] {
        refused(&with(extra));
    }
}

#[test]
fn what_the_panel_manages_is_added_to_each_server_block() {
    let text = "server {\n    listen 80;\n    listen [::]:80;\n    server_name a.test; # ü\n}\n\
                server {\n    listen 80;\n}\n";
    let lines = ["deny 192.0.2.1;".to_owned()];
    let kept = compose(text, &lines, None).unwrap();
    assert_eq!(
        kept.matches("{\n    deny 192.0.2.1;\n").count(),
        2,
        "{kept}"
    );
    assert_eq!(kept.matches("listen 80;").count(), 2);

    let moved = compose(text, &lines, Some("unix:/run/x.sock")).unwrap();
    assert_eq!(
        moved.matches("listen unix:/run/x.sock;").count(),
        2,
        "{moved}"
    );
    assert!(
        !moved.contains("listen 80") && !moved.contains("[::]"),
        "{moved}"
    );
    assert!(moved.contains("server_name a.test; # ü"), "{moved}");
}

#[test]
fn access_log_off_cannot_disable_managed_logging() {
    let text = with("access_log off;");
    accepted(&text);

    let kept = compose(
        &text,
        &["access_log /home/cayci/logs/quota.log acpalius_quota;".to_owned()],
        None,
    )
    .unwrap();
    assert!(!kept.contains("access_log off;"), "{kept}");
    assert!(
        kept.contains("access_log /home/cayci/logs/quota.log acpalius_quota;"),
        "{kept}"
    );
}

#[test]
fn only_a_two_letter_prefix_may_be_reused_mid_path() {
    accepted(&with(
        "location / { rewrite ^/([a-z][a-z])(/|$) /pages/$1/anon$uri/index.html last; }",
    ));
    refused(&with(
        "location / { rewrite ^/(..)(/|$) /pages/$1/index.html last; }",
    ));
}
