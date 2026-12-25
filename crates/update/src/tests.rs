//! The fixtures were signed with minisign 2.0.1 (`-G -E`, then `-S`) by a throwaway key whose
//! secret half was deleted right away.

use super::*;

const GOOD: &[u8] = include_bytes!("fixtures/good.json");
const GOOD_SIG: &str = include_str!("fixtures/good.json.minisig");

fn test_key() -> &'static str {
    include_str!("fixtures/test-key.pub").lines().nth(1).unwrap_or_default()
}

#[test]
fn a_signed_manifest_is_read() {
    let release = verify(GOOD, GOOD_SIG, &[test_key()]);
    assert_eq!(
        release,
        Ok(Release {
            version: Version([1, 2, 3]),
            date: "2026-01-31".into(),
            notes: "First line\nSecond line".into(),
            mac: Some(Asset {
                name: "ftpcraft-1.2.3-macos-universal.tar.gz".into(),
                size: 5,
                sha256: [0xab; 32],
            }),
        })
    );
}

#[test]
fn any_of_the_keys_will_do_but_no_other() {
    assert!(verify(GOOD, GOOD_SIG, &[PUBLIC_KEYS[0], test_key()]).is_ok());
    assert_eq!(verify(GOOD, GOOD_SIG, &PUBLIC_KEYS), Err(Error::Signature));
    assert_eq!(verify(GOOD, GOOD_SIG, &[]), Err(Error::Signature));
}

#[test]
fn changed_bytes_and_broken_signatures_are_refused() {
    let mut changed = GOOD.to_vec();
    changed.push(b' ');
    assert_eq!(verify(&changed, GOOD_SIG, &[test_key()]), Err(Error::Signature));
    assert_eq!(verify(GOOD, "nonsense", &[test_key()]), Err(Error::Signature));
    // The trusted comment is signed too.
    let edited = GOOD_SIG.replace("test fixture", "test fixturE");
    assert_eq!(verify(GOOD, &edited, &[test_key()]), Err(Error::Signature));
}

#[test]
fn signed_but_unsuitable_manifests_are_refused() {
    let newer = verify(
        include_bytes!("fixtures/newer.json"),
        include_str!("fixtures/newer.json.minisig"),
        &[test_key()],
    );
    assert_eq!(newer, Err(Error::NewerFormat));
    let other = verify(
        include_bytes!("fixtures/other-app.json"),
        include_str!("fixtures/other-app.json.minisig"),
        &[test_key()],
    );
    assert_eq!(other, Err(Error::Manifest));
}

#[test]
fn the_built_in_keys_are_valid_and_different() {
    for key in PUBLIC_KEYS {
        assert!(PublicKey::from_base64(key).is_ok(), "{key}");
        assert_ne!(key, test_key());
    }
    assert_ne!(PUBLIC_KEYS[0], PUBLIC_KEYS[1]);
}

#[test]
fn versions_compare_as_numbers() {
    assert!(Version::parse("0.10.0") > Version::parse("0.9.9"));
    for bad in ["", "1.2", "1.2.3.4", "1.2.x", "+1.2.3", "1.2.3-beta", " 1.2.3"] {
        assert_eq!(Version::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn file_names_that_could_change_the_address_are_refused() {
    let file = |name: &str, sha256: &str| {
        asset(&File {
            name: name.into(),
            size: 1,
            sha256: sha256.into(),
        })
    };
    let hash = "0".repeat(64);
    assert!(file("a-1.2.3.tar.gz", &hash).is_some());
    for name in ["", "../x", "a/b", ".hidden", "a?b", "a#b", "a b", "%2e%2e"] {
        assert!(file(name, &hash).is_none(), "{name:?}");
    }
    for bad in ["", "zz", &"g".repeat(64), &"é".repeat(32)] {
        assert!(file("a", bad).is_none());
    }
}
