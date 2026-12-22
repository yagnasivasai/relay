use super::*;
use russh::keys::{Algorithm, PrivateKey};

#[test]
fn openssh_patterns_hashes_and_host_ports() {
    assert!(matches_host(
        "*.example.test,!blocked.example.test",
        "OK.example.test"
    ));
    assert!(!matches_host(
        "*.example.test,!blocked.example.test",
        "blocked.example.test"
    ));
    assert!(!matches_host("example.test", "[example.test]:2222"));
    let hashed = "|1|MTIzNDU2Nzg5MDEyMzQ1Njc4OTA=|aSSf7QDyDHVOS21iqF3NSakjM5I=";
    assert!(matches_host(hashed, "[example.test]:2222"));
    assert!(!matches_host(hashed, "[example.test]:2223"));
}

#[test]
fn known_hosts_requires_the_recorded_key() -> Result<()> {
    let expected = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let other = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let entry = format!("example.test {}", expected.public_key().to_openssh()?);
    let trust = HostTrust::parse(&entry, "example.test")?;
    assert!(trust.verify(&expected.public_key().clone().into()).is_ok());
    assert!(trust.verify(&other.public_key().clone().into()).is_err());
    assert!(HostTrust::parse(&entry, "unknown.test").is_err());
    let ca_only = HostTrust::parse(&format!("@cert-authority {entry}"), "example.test")?;
    assert!(
        ca_only
            .verify(&expected.public_key().clone().into())
            .is_err()
    );
    Ok(())
}
#[test]
fn host_certificates_require_a_trusted_ca_and_matching_principal() -> Result<()> {
    use russh::keys::ssh_key::certificate::{Builder, CertType};
    let ca = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let host = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
    let line = format!("example.test {}", ca.public_key().to_openssh()?);
    let trust = HostTrust::parse(&format!("@cert-authority {line}"), "example.test")?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let cert = |principal: &str, end| -> Result<PublicKeyOrCertificate> {
        let mut cert = Builder::new(
            vec![1; 16],
            host.public_key().key_data().clone(),
            now - 300,
            end,
        )?;
        cert.cert_type(CertType::Host)?.valid_principal(principal)?;
        Ok(cert.sign(&ca)?.into())
    };
    let accepted = cert("example.test", now + 300)?;
    trust.verify(&accepted)?;
    assert!(trust.verify(&cert("other.test", now + 300)?).is_err());
    assert!(trust.verify(&cert("example.test", now - 1)?).is_err());
    assert!(
        HostTrust::parse(
            &format!("@cert-authority {line}\n@revoked {line}"),
            "example.test"
        )?
        .verify(&accepted)
        .is_err()
    );
    Ok(())
}

#[test]
fn trust_on_first_use_pins_and_rejects_key_changes() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("trust").join("fixture.pin");
    remember_first_key(&path, "SHA256:first")?;
    remember_first_key(&path, "SHA256:first")?;
    assert!(remember_first_key(&path, "SHA256:changed").is_err());
    assert_eq!(std::fs::read_to_string(&path)?.trim(), "SHA256:first");
    Ok(())
}
