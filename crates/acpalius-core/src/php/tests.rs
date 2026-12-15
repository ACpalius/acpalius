use super::*;

fn values() -> PhpValues {
    PhpValues {
        memory_limit_mb: 256,
        max_execution_time: 60,
        max_input_time: 60,
        max_input_vars: 1000,
        post_max_size_mb: 64,
        upload_max_filesize_mb: 64,
    }
}

#[test]
fn defaults_are_valid_and_limits_are_enforced() {
    assert!(PhpSettings::new(values(), "").is_ok());
    assert_eq!(PhpSettings::default().values(), values());
    for broken in [
        PhpValues {
            memory_limit_mb: 16,
            ..values()
        },
        PhpValues {
            max_execution_time: 0,
            ..values()
        },
        PhpValues {
            max_execution_time: 4000,
            ..values()
        },
        PhpValues {
            max_input_vars: 1,
            ..values()
        },
        PhpValues {
            post_max_size_mb: 10_000,
            ..values()
        },
        // An upload has to fit inside the request that carries it.
        PhpValues {
            upload_max_filesize_mb: 65,
            ..values()
        },
    ] {
        assert!(PhpSettings::new(broken, "").is_err(), "{broken:?}");
    }
}

#[test]
fn extra_directives_are_plain_ini_lines() {
    let directives = PhpDirectives::parse(
        "; a comment\n\ndate.timezone = Europe/Istanbul\n# another\n  display_errors=Off  \n\
         error_reporting = E_ALL & ~E_NOTICE",
    )
    .unwrap();
    assert_eq!(
        directives.pairs(),
        [
            ("date.timezone".to_owned(), "Europe/Istanbul".to_owned()),
            ("display_errors".to_owned(), "Off".to_owned()),
            ("error_reporting".to_owned(), "E_ALL & ~E_NOTICE".to_owned()),
        ]
    );
}

#[test]
fn directives_cannot_rewrite_the_pool_or_leave_the_site() {
    for input in [
        "[global]",
        "[evil]\nuser = root",
        "php_admin_value[open_basedir] = /",
        "open_basedir = /",
        "extension = evil.so",
        "zend_extension=evil.so",
        "extension_dir = /tmp",
        "error_log = /tmp/x",
        "upload_tmp_dir = /home/site2/tmp",
        "sys_temp_dir = /tmp",
        "memory_limit = 1G",
        "post_max_size = 1G",
        "no_equals_sign",
        "a = \"quoted\"",
        "a = ${HOME}",
        "a = $pool",
        "a = b\\",
        "a =",
        "A-B = 1",
        "user=root ; x\nlisten = 127.0.0.1:9000",
    ] {
        assert!(PhpDirectives::parse(input).is_err(), "accepted {input:?}");
    }
}

#[test]
fn the_web_root_stays_below_the_project_root() {
    assert_eq!(
        WebRoot::parse("").unwrap().below("/s/htdocs/example.com"),
        "/s/htdocs/example.com"
    );
    assert_eq!(
        WebRoot::parse("public")
            .unwrap()
            .below("/s/htdocs/example.com"),
        "/s/htdocs/example.com/public"
    );
    assert_eq!(
        WebRoot::parse("/web/public/").unwrap().as_str(),
        "web/public"
    );
    for input in ["..", "a/../..", "a b", "$x", "a;b", "{a}"] {
        assert!(WebRoot::parse(input).is_err(), "accepted {input:?}");
    }
    assert_eq!(WebRoot::default_for(Framework::Laravel).as_str(), "public");
    assert_eq!(WebRoot::default_for(Framework::Generic).as_str(), "");
}

#[test]
fn server_settings_accept_only_the_listed_directives() {
    let accepted = "memory_limit = 256M\nupload_max_filesize = 64M\n\
                    date.timezone = Europe/Istanbul\nerror_reporting = E_ALL & ~E_NOTICE\n\
                    display_errors = Off\nopcache.jit = tracing";
    assert!(PhpIni::parse(accepted).is_ok());
    // Harmless or not, a directive nobody has listed is refused.
    for input in [
        "ffi.enable = true",
        "disable_functions = exec",
        "apc.preload_path = x",
        "error_prepend_string = x",
        "opcache.lockfile_path = x",
        "session.save_handler = files",
        "xdebug.mode = debug",
    ] {
        assert!(PhpIni::parse(input).is_err(), "accepted {input:?}");
    }
    // What arrives over IPC is held to the same list.
    let sent = r#"[{"name":"ffi.enable","value":"true"}]"#;
    assert!(serde_json::from_str::<PhpIni>(sent).is_err());
}
