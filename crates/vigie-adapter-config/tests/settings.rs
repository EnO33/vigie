//! Integration tests of the TOML settings adapter: they touch the file system.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    missing_docs,
    reason = "tests"
)]

use std::fs::{self, File};
use std::path::PathBuf;

use vigie_adapter_config::TomlSettings;
use vigie_app::ai::{ModelNameError, ProviderKind};
use vigie_app::ports::{Settings, SettingsError};
use vigie_domain::{OllamaEndpointError, SearchEngine, SearchEngineError};

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("vigie-cfg-{}-{name}", std::process::id()));
        drop(fs::remove_dir_all(&d)); // a leftover from a crashed run must not leak in
        fs::create_dir_all(&d).unwrap();
        Self(d)
    }
    fn file(&self, content: &[u8]) -> TomlSettings {
        let p = self.0.join("config.toml");
        fs::write(&p, content).unwrap();
        TomlSettings::at(p)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

#[test]
fn missing_or_empty_is_none() {
    let d = Dir::new("none");
    assert_eq!(TomlSettings::at(d.0.join("nope")).search_engine(), Ok(None));
    assert_eq!(d.file(b"").search_engine(), Ok(None));
    assert_eq!(d.file(b"[search]\n").search_engine(), Ok(None));
}

#[test]
fn valid_template() {
    let d = Dir::new("ok");
    let s = d.file(b"[search]\ntemplate = \"https://example.org/s?q={query}\"\n");
    let expected = SearchEngine::parse("https://example.org/s?q={query}").unwrap();
    assert_eq!(s.search_engine(), Ok(Some(expected)));
}

#[test]
fn invalid_templates() {
    let d = Dir::new("tpl");
    assert_eq!(
        d.file(b"[search]\ntemplate = \"http://e.org/?q={query}\"")
            .search_engine(),
        Err(SettingsError::InvalidSearchEngine(
            SearchEngineError::NotHttps
        ))
    );
    assert_eq!(
        d.file(b"[search]\ntemplate = \"https://e.org/\"")
            .search_engine(),
        Err(SettingsError::InvalidSearchEngine(
            SearchEngineError::Placeholder
        ))
    );
}

#[test]
fn malformed() {
    let d = Dir::new("bad");
    for content in [
        &b"[search"[..],
        b"[search]\ntemplat = \"x\"",
        b"[search]\ntemplate = 3",
        b"other = 1",
        b"\xff\xfe",
    ] {
        assert_eq!(
            d.file(content).search_engine(),
            Err(SettingsError::Malformed)
        );
    }
}

#[test]
fn history_enabled_rules() {
    let d = Dir::new("hist");
    assert_eq!(
        TomlSettings::at(d.0.join("nope")).history_enabled(),
        Ok(true)
    );
    for (content, want) in [
        (&b""[..], true),
        (b"[history]\n", true),
        (b"[history]\nenabled = true", true),
        (b"[history]\nenabled = false", false),
        (b"[search]\ntemplate = \"https://e.org/?q={query}\"", true),
    ] {
        assert_eq!(d.file(content).history_enabled(), Ok(want));
    }
}

#[test]
fn history_malformed_without_leak() {
    let d = Dir::new("histbad");
    for content in [
        &b"[history]\nenabled = \"SECRET-TOKEN\""[..],
        b"[history]\nretention = 3",
    ] {
        let err = d.file(content).history_enabled().unwrap_err();
        assert_eq!(err, SettingsError::Malformed);
        assert!(!format!("{err} {err:?}").contains("SECRET-TOKEN"));
    }
}

#[test]
fn history_search_unchanged_and_same_file_errors() {
    let d = Dir::new("histsame");
    let s = d.file(b"[history]\nenabled = false\n");
    assert_eq!(s.search_engine(), Ok(None));
    assert_eq!(
        TomlSettings::at(&d.0).history_enabled(),
        Err(SettingsError::Unreadable)
    );
    let big = d.file(&b"#".repeat(65_537));
    assert_eq!(big.history_enabled(), Err(SettingsError::TooLarge));
}

#[test]
fn size_limit() {
    let d = Dir::new("big");
    let limit = 65_536;
    let mut ok = b"#".repeat(limit);
    assert_eq!(d.file(&ok).search_engine(), Ok(None));
    ok.push(b'#');
    assert_eq!(d.file(&ok).search_engine(), Err(SettingsError::TooLarge));
}

#[test]
fn directory_is_unreadable() {
    let d = Dir::new("dir");
    assert_eq!(
        TomlSettings::at(&d.0).search_engine(),
        Err(SettingsError::Unreadable)
    );
}

#[test]
fn open_error_other_than_not_found_is_unreadable() {
    let d = Dir::new("notdir");
    d.file(b"");
    // `config.toml` is a file: `config.toml/x` gives ENOTDIR.
    let under_file = TomlSettings::at(d.0.join("config.toml").join("x"));
    assert_eq!(under_file.search_engine(), Err(SettingsError::Unreadable));
}

#[test]
fn fifo_is_unreadable_without_blocking() {
    let d = Dir::new("fifo");
    let p = d.0.join("config.toml");
    let made = std::process::Command::new("mkfifo")
        .arg(&p)
        .status()
        .unwrap();
    assert!(made.success());
    let (tx, rx) = std::sync::mpsc::channel();
    // Si le correctif manque, ce thread reste bloqué dans open(2) : on le laisse.
    std::thread::spawn(move || drop(tx.send(TomlSettings::at(p).search_engine())));
    let got = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert_eq!(got, Err(SettingsError::Unreadable));
}

#[test]
fn no_read_permission_is_unreadable() {
    use std::os::unix::fs::PermissionsExt;
    let d = Dir::new("perm");
    let s = d.file(b"");
    let p = d.0.join("config.toml");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
    if File::open(&p).is_ok() {
        // root ignore les droits : le cas n'est pas testable.
        return;
    }
    assert_eq!(s.search_engine(), Err(SettingsError::Unreadable));
}

#[test]
fn errors_do_not_leak_content() {
    let d = Dir::new("leak");
    let err = d
        .file(b"SECRET-TOKEN = 1\n[search")
        .search_engine()
        .unwrap_err();
    assert!(!format!("{err} {err:?}").contains("SECRET-TOKEN"));
}

fn model(s: &TomlSettings, p: ProviderKind) -> Result<Option<String>, SettingsError> {
    s.ai_model(p).map(|m| m.map(|m| m.as_str().to_owned()))
}

const ALL: [ProviderKind; 4] = [
    ProviderKind::Anthropic,
    ProviderKind::OpenAi,
    ProviderKind::Mistral,
    ProviderKind::Ollama,
];

#[test]
fn ai_model_absent_is_none() {
    let d = Dir::new("aimissing");
    // `Dir::file` reuses one path and reads are lazy: assert right after each write.
    let contents: [&[u8]; 3] = [
        b"",
        b"[ai]\n",
        b"[ai.openai]\n[ai.ollama]\nendpoint = \"http://127.0.0.1\"",
    ];
    let missing = TomlSettings::at(d.0.join("nope"));
    for p in ALL {
        assert_eq!(model(&missing, p), Ok(None));
    }
    for content in contents {
        let s = d.file(content);
        for p in ALL {
            assert_eq!(model(&s, p), Ok(None), "{content:?}");
        }
    }
}

#[test]
fn ai_model_is_per_provider() {
    let d = Dir::new("aiprov");
    let s = d.file(b"[ai.openai]\nmodel = \"gpt-x\"\n[ai.ollama]\nmodel = \"llama3.2:3b\"");
    assert_eq!(model(&s, ProviderKind::OpenAi), Ok(Some("gpt-x".into())));
    assert_eq!(
        model(&s, ProviderKind::Ollama),
        Ok(Some("llama3.2:3b".into()))
    );
    assert_eq!(model(&s, ProviderKind::Mistral), Ok(None));
    assert_eq!(model(&s, ProviderKind::Anthropic), Ok(None));
}

#[test]
fn ai_model_errors() {
    let d = Dir::new("aibad");
    let s = d.file(b"[ai.openai]\nmodel = \"bad model\"");
    assert_eq!(
        s.ai_model(ProviderKind::OpenAi),
        Err(SettingsError::InvalidModel(
            ModelNameError::InvalidCharacter
        ))
    );
    assert_eq!(model(&s, ProviderKind::Mistral), Ok(None));
    let empty = d.file(b"[ai.mistral]\nmodel = \"\"");
    assert_eq!(
        empty.ai_model(ProviderKind::Mistral),
        Err(SettingsError::InvalidModel(ModelNameError::Empty))
    );
    for content in [
        &b"[ai.openai]\nmodel = 3"[..],
        b"[ai.openai]\nbase_url = \"https://e.org\"",
        b"[ai.groq]\nmodel = \"x\"",
        b"[ai]\nmodel = \"x\"",
    ] {
        let bad = d.file(content);
        for p in ALL {
            assert_eq!(bad.ai_model(p), Err(SettingsError::Malformed));
        }
        assert_eq!(bad.ollama_endpoint(), Err(SettingsError::Malformed));
    }
}

#[test]
fn ollama_cloud_model_rejected_only_for_ollama() {
    let d = Dir::new("aicloud");
    for name in ["gpt-oss:20b:cloud", "gpt-oss:120b-cloud"] {
        let s = d.file(
            format!("[ai.ollama]\nmodel = \"{name}\"\n[ai.openai]\nmodel = \"{name}\"").as_bytes(),
        );
        assert_eq!(
            s.ai_model(ProviderKind::Ollama),
            Err(SettingsError::InvalidModel(ModelNameError::CloudModel))
        );
        assert_eq!(model(&s, ProviderKind::OpenAi), Ok(Some(name.into())));
    }
}

#[test]
fn ollama_endpoint_rules() {
    let d = Dir::new("aiep");
    assert_eq!(d.file(b"").ollama_endpoint(), Ok(None));
    assert_eq!(
        d.file(b"[ai.ollama]\nmodel = \"m\"").ollama_endpoint(),
        Ok(None)
    );
    let ok = d.file(b"[ai.ollama]\nendpoint = \"http://localhost:11434\"");
    assert_eq!(
        ok.ollama_endpoint().unwrap().unwrap().as_str(),
        "http://127.0.0.1:11434/"
    );
    let remote = d.file(b"[ai.ollama]\nendpoint = \"http://192.168.1.10:11434\"");
    assert_eq!(
        remote.ollama_endpoint(),
        Err(SettingsError::InvalidOllamaEndpoint(
            OllamaEndpointError::NotLoopback
        ))
    );
}

#[test]
fn invalid_endpoint_does_not_leak() {
    let d = Dir::new("aileak");
    let s = d.file(b"[ai.ollama]\nendpoint = \"http://sk-vigie-witness-x@127.0.0.1\"");
    let err = s.ollama_endpoint().unwrap_err();
    assert!(!format!("{err} {err:?}").contains("sk-vigie-witness-x"));
}

#[test]
fn bad_ai_table_never_switches_history_back_on() {
    let d = Dir::new("aihist");
    // Structural error in [ai]: history is an error, not the default `true`.
    let s = d.file(b"[history]\nenabled = false\n[ai.openai]\nbase_url = \"x\"");
    assert_eq!(s.history_enabled(), Err(SettingsError::Malformed));
    assert_eq!(s.search_engine(), Err(SettingsError::Malformed));
    // Semantic error in [ai]: other settings are unaffected and keep their values.
    let semantic = d.file(b"[history]\nenabled = false\n[ai.openai]\nmodel = \"bad model\"");
    assert_eq!(semantic.history_enabled(), Ok(false));
    assert_eq!(semantic.search_engine(), Ok(None));
}

#[cfg(target_os = "linux")] // inotify is Linux-only
#[test]
fn fifo_is_refused_before_any_open() {
    use rustix::fs::inotify;
    let d = Dir::new("fifo-held");
    let p = d.0.join("config.toml");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &p,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .unwrap();
    // The `stat` check must refuse the FIFO before any open: inotify sees no `IN_OPEN`.
    let ino = inotify::init(inotify::CreateFlags::NONBLOCK).unwrap();
    inotify::add_watch(&ino, &p, inotify::WatchFlags::OPEN).unwrap();
    assert_eq!(
        TomlSettings::at(p).search_engine(),
        Err(SettingsError::Unreadable)
    );
    let mut buf = [std::mem::MaybeUninit::uninit(); 256];
    assert_eq!(
        inotify::Reader::new(&ino, &mut buf).next().err(),
        Some(rustix::io::Errno::WOULDBLOCK)
    );
}

#[test]
fn oversized_file_is_refused_before_any_open() {
    use std::os::unix::fs::PermissionsExt;
    if rustix::process::geteuid().is_root() {
        // Skipped: root bypasses the file mode, so the open would succeed.
        return;
    }
    let d = Dir::new("big-unreadable");
    let p = d.0.join("config.toml");
    fs::write(&p, vec![b'#'; 64 * 1024 + 1]).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o200)).unwrap();
    // An open would fail with `Unreadable`: only the `stat` size check gives `TooLarge`.
    assert_eq!(
        TomlSettings::at(p).search_engine(),
        Err(SettingsError::TooLarge)
    );
}

#[cfg(target_os = "linux")]
#[test]
fn leftover_directory_does_not_break_dir_new() {
    let first = Dir::new("leftover");
    let p = first.0.join("config.toml");
    rustix::fs::mknodat(
        rustix::fs::CWD,
        &p,
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .unwrap();
    // Same name: a leftover FIFO must be cleared (mknodat EEXIST, or a blocking write).
    let second = Dir::new("leftover");
    assert!(!second.0.join("config.toml").exists());
}

#[test]
fn ai_default_provider_absent_is_none() {
    let d = Dir::new("dpnone");
    assert_eq!(
        TomlSettings::at(d.0.join("nope")).ai_default_provider(),
        Ok(None)
    );
    for content in [
        &b""[..],
        b"[ai]\n",
        b"[ai.openai]\nmodel = \"m\"",
        b"[search]\ntemplate = \"https://e.org/?q={query}\"",
    ] {
        assert_eq!(d.file(content).ai_default_provider(), Ok(None));
    }
}

#[test]
fn ai_default_provider_reads_every_name_beside_other_keys() {
    let d = Dir::new("dpok");
    for kind in ALL {
        let s = d.file(
            format!(
                "[ai]\ndefault_provider = \"{}\"\n[ai.openai]\nmodel = \"gpt-x\"",
                kind.name()
            )
            .as_bytes(),
        );
        assert_eq!(s.ai_default_provider(), Ok(Some(kind)));
        assert_eq!(model(&s, ProviderKind::OpenAi), Ok(Some("gpt-x".into())));
    }
}

#[test]
fn ai_default_provider_rejects_bad_values_without_echoing_them() {
    let d = Dir::new("dpbad");
    for name in [
        "OpenAI",
        "gpt",
        "",
        "openai ",
        " openai",
        "opеnai",
        "ollama\\n",
    ] {
        let s = d.file(format!("[ai]\ndefault_provider = \"{name}\"").as_bytes());
        let err = s.ai_default_provider().expect_err("unknown name");
        assert_eq!(err, SettingsError::InvalidProvider, "{name:?}");
        assert!(!format!("{err:?}{err}").contains("gpt"));
    }
    for content in [
        &b"[ai]\ndefault_provider = 3"[..],
        b"[ai]\ndefault_provider = [\"openai\"]",
    ] {
        assert_eq!(
            d.file(content).ai_default_provider(),
            Err(SettingsError::Malformed)
        );
    }
}

#[test]
fn ai_default_provider_file_errors() {
    let d = Dir::new("dpfile");
    let len = usize::try_from(64 * 1024 + 1).expect("fits usize");
    assert_eq!(
        d.file(&vec![b' '; len]).ai_default_provider(),
        Err(SettingsError::TooLarge)
    );
    assert_eq!(
        TomlSettings::at(&d.0).ai_default_provider(),
        Err(SettingsError::Unreadable)
    );
}
