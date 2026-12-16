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
        "disable_functions = exec;rm",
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

#[test]
fn every_server_directive_has_an_input_its_own_check_accepts() {
    for name in SERVER_DIRECTIVES {
        let sample = match directive_input(name) {
            DirectiveInput::Switch => "on".to_owned(),
            DirectiveInput::Number(min, _) => min.to_string(),
            DirectiveInput::Size(min, _) => min.to_string(),
            DirectiveInput::Choice(words) => words[0].to_owned(),
            DirectiveInput::Text => match *name {
                "date.timezone" => "Europe/Istanbul".to_owned(),
                "opcache.jit" => "off".to_owned(),
                "disable_functions" => "exec".to_owned(),
                _ => "E_ALL".to_owned(),
            },
        };
        assert!(
            PhpIni::parse(&format!("{name} = {sample}")).is_ok(),
            "{name} = {sample}"
        );
    }
}

#[test]
fn the_new_directives_refuse_values_outside_their_range() {
    for input in [
        "realpath_cache_ttl = 90000",
        "opcache.max_wasted_percentage = 51",
        "session.gc_divisor = 0",
        "session.gc_probability = 101",
        "session.cookie_samesite = lax; x",
        "session.cookie_samesite = Sometimes",
        "short_open_tag = maybe",
        "realpath_cache_size = 5G",
        "output_buffering = abc",
    ] {
        assert!(PhpIni::parse(input).is_err(), "accepted {input:?}");
    }
}

#[test]
fn one_directive_is_set_or_removed_and_the_rest_stay() {
    let ini = PhpIni::parse("memory_limit = 256M\nexpose_php = off").unwrap();
    let ini = ini.with("realpath_cache_ttl", Some("600")).unwrap();
    assert_eq!(ini.get("realpath_cache_ttl"), Some("600"));
    let ini = ini.with("memory_limit", Some("512M")).unwrap();
    assert_eq!(ini.get("memory_limit"), Some("512M"));
    let ini = ini.with("expose_php", None).unwrap();
    assert_eq!(ini.get("expose_php"), None);
    assert_eq!(ini.text().lines().count(), 2);
    assert!(ini.with("memory_limit", Some("lots")).is_err());
    assert!(ini.with("auto_prepend_file", Some("x")).is_err());
}

#[test]
fn every_preset_is_accepted_and_switching_takes_the_strict_values_back() {
    let own = PhpIni::parse("date.timezone = Europe/Istanbul").unwrap();
    let strict = PhpPreset::Security.apply(&own).unwrap();
    assert_eq!(strict.get("allow_url_fopen"), Some("Off"));
    assert!(strict.get("disable_functions").is_some());
    for preset in [PhpPreset::Balanced, PhpPreset::Performance] {
        let next = preset.apply(&strict).unwrap();
        assert_eq!(next.get("disable_functions"), None);
        assert_eq!(next.get("session.cookie_secure"), None);
        assert_eq!(next.get("date.timezone"), Some("Europe/Istanbul"));
    }
}
