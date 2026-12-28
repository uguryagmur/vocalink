//! Where a key may be kept, and which addresses it may ever be sent to.

use crate::common::Temp;
use vocalink::{
    net::address,
    settings::{Settings, Values},
};

const KEY: &str = "sk-test-4f9a1c7e";

#[test]
fn only_encrypted_addresses_leave_the_computer() {
    for good in [
        "https://example.org/v1",
        "http://localhost:11434/v1",
        "http://127.0.0.1/v1",
        "http://[::1]:1234/v1",
    ] {
        assert!(address(good).is_ok(), "{good}");
    }
    for bad in [
        "http://example.org/v1",
        "http://192.168.1.2/v1",
        "http://localhost.example.org/v1",
        "ftp://localhost/v1",
        "https://key@example.org/v1",
        "https://example.org/v1?key=1",
        "http://localhost\\@example.org",
        "example.org/v1",
        "",
    ] {
        assert!(address(bad).is_err(), "{bad}");
    }
    assert_eq!(address("https://Example.org/v1").unwrap().1, "example.org");
}

#[test]
fn keys_are_kept_apart_and_private() {
    let dir = Temp::new();
    // A leftover that everybody can read must not receive a key.
    std::fs::write(dir.0.join("secrets.tmp"), "old").unwrap();
    let settings = Settings::open(&dir.0);
    settings.set_key("speech", KEY).unwrap();
    assert_eq!(settings.key("speech"), KEY);
    assert_eq!(settings.key("assistant"), "");
    assert!(settings.set_key("other", "x").is_err());
    let refused = settings.set_key("speech", "sk bad\n").unwrap_err();
    assert!(!refused.to_string().contains("sk bad"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file = std::fs::metadata(dir.0.join("secrets.json")).unwrap();
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
    }
    settings.set_key("speech", "").unwrap();
    assert_eq!(settings.key("speech"), "");
}

#[test]
fn a_key_does_not_follow_to_another_host() {
    let dir = Temp::new();
    let settings = Settings::open(&dir.0);
    let url = |u: &str| {
        let u = u.to_string();
        move |v: &mut Values| v.cloud.assistant.url = u
    };
    settings
        .change_with_keys(url("https://one.invalid/v1"), None, Some("sk-one"))
        .unwrap();
    settings.change(url("https://one.invalid/v2")).unwrap();
    assert_eq!(settings.key("assistant"), "sk-one");
    settings.change(url("https://two.invalid/v1")).unwrap();
    assert_eq!(settings.key("assistant"), "");
    settings
        .change_with_keys(url("https://one.invalid/v1"), None, Some("sk-new"))
        .unwrap();
    assert_eq!(settings.key("assistant"), "sk-new");
}
