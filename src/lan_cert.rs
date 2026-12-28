//! Generate a device-specific, short-lived TLS chain locally.
//! No trust store, firewall, listener, router or external service is modified.
use anyhow::{bail, Context};
use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    net::Ipv4Addr,
    path::Path,
};
use time::{Duration, OffsetDateTime};
use zeroize::Zeroizing;

fn new_file(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

pub fn generate(ip: Ipv4Addr, directory: &Path) -> anyhow::Result<()> {
    // Only private LAN/RFC6598 overlay IPv4, plus loopback fixtures.
    if !(crate::gui_setup::supported_private_ipv4(ip) || ip.is_loopback()) {
        bail!("Choose a private LAN or preconfigured overlay IPv4 address (or loopback for tests)");
    }
    if !directory.is_absolute() {
        bail!("Certificate output directory must be an absolute local path");
    }
    if directory.exists() {
        bail!("Certificate directory already exists; no certificates were overwritten");
    }

    let now = OffsetDateTime::now_utc();
    let before = now - Duration::minutes(5);
    let after = now + Duration::days(180);
    let mut ca = CertificateParams::new(Vec::<String>::new())?;
    ca.distinguished_name
        .push(DnType::CommonName, format!("Hambone Local CA {ip}"));
    ca.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    ca.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    ca.not_before = before;
    ca.not_after = after + Duration::days(1);
    let ca_key = KeyPair::generate()?;
    let ca_cert = ca.self_signed(&ca_key)?;
    let issuer = Issuer::new(ca, ca_key);

    let mut leaf = CertificateParams::new(vec![ip.to_string()])?;
    leaf.distinguished_name
        .push(DnType::CommonName, format!("Hambone {ip}"));
    leaf.not_before = before;
    leaf.not_after = after;
    leaf.use_authority_key_identifier_extension = true;
    leaf.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    leaf.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let leaf_key = KeyPair::generate()?;
    let leaf = leaf.signed_by(&leaf_key, &issuer)?;
    drop(issuer); // CA private key is never serialized, uploaded, or retained.
    let key_pem = Zeroizing::new(leaf_key.serialize_pem());

    let parent = directory
        .parent()
        .context("Missing certificate output parent")?;
    fs::create_dir_all(parent)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    // create_dir fails on existing output; no replacing or deleting files.
    builder.create(directory)?;
    new_file(&directory.join("hambone-root.cer"), ca_cert.der().as_ref())?;
    new_file(
        &directory.join("hambone-root.pem"),
        ca_cert.pem().as_bytes(),
    )?;
    let chain = format!("{}{}", leaf.pem(), ca_cert.pem());
    new_file(&directory.join("server-chain.pem"), chain.as_bytes())?;
    new_file(&directory.join("server-key.pem"), key_pem.as_bytes())?;
    let fingerprint = Sha256::digest(ca_cert.der().as_ref())
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":");
    println!("Generated private HTTPS certificates for {ip} (valid for 180 days).");
    println!("Root SHA-256 fingerprint: {fingerprint}");
    println!(
        "Transfer only hambone-root.cer to your own phone: {}",
        directory.display()
    );
    println!("Never transfer server-key.pem. The CA signing key was not saved.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_public_ip_and_existing_directory() {
        let t = tempfile::tempdir().unwrap();
        let bad = t.path().join("bad");
        assert!(generate("8.8.8.8".parse().unwrap(), &bad).is_err());
        assert!(!bad.exists());
        let out = t.path().join("certs");
        generate("127.0.0.1".parse().unwrap(), &out).unwrap();
        assert!(out.join("hambone-root.cer").is_file());
        let previous = fs::read(out.join("server-key.pem")).unwrap();
        assert!(generate("127.0.0.1".parse().unwrap(), &out).is_err());
        assert_eq!(fs::read(out.join("server-key.pem")).unwrap(), previous);
        assert_eq!(fs::read_dir(out).unwrap().count(), 4);
        let overlay = t.path().join("overlay");
        generate("100.64.2.3".parse().unwrap(), &overlay).unwrap();
        assert!(overlay.join("hambone-root.cer").is_file());
        assert!(generate(
            "100.128.2.3".parse().unwrap(),
            &t.path().join("not-overlay")
        )
        .is_err());
    }
}
