use data_encoding::BASE64;

use super::*;

const ED25519: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAQtLgrE26OJTz5p6hC/Ysl9wfyWuNOA+ti4leqDfu5v";
const RSA_1024: &str = "ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAAAgQDcQqz68zhRNxN9T2DyWsd4hgibUJy+b0EkFwckIYDvde17gGwQavkwZMkCG1IltAVa+Y0IGsAUYiXt72n864SEF3Xeo/kPG17exd7Mq34fQJk4awTGwzGrKt3pt+0Esnv4x8N2Arve1ksoOmXTpi9iRPzT8+CFYDD1saz4Rz2GHQ==";

fn line(kind: &str, fields: &[&[u8]]) -> String {
    let mut blob = Vec::new();
    for field in std::iter::once(&kind.as_bytes()).chain(fields) {
        blob.extend_from_slice(&u32::try_from(field.len()).unwrap().to_be_bytes());
        blob.extend_from_slice(field);
    }
    format!("{kind} {}", BASE64.encode(&blob))
}

fn rsa(modulus_bytes: usize) -> String {
    let mut n = vec![0u8; 1];
    n.extend(std::iter::repeat_n(0xAB, modulus_bytes));
    line("ssh-rsa", &[&[1, 0, 1], &n])
}

#[test]
fn accepts_a_real_key_and_matches_ssh_keygen() {
    let key = SshPublicKey::parse(&format!("  {ED25519} ali@laptop\n")).unwrap();
    assert_eq!(key.as_str(), ED25519);
    assert_eq!(
        key.fingerprint(),
        "SHA256:w11XLDyfXrS3a7441/LpnW3qNev+r3CXfVdMMf+lupg"
    );
}

#[test]
fn accepts_every_supported_type() {
    let point = [4u8; 65];
    for key in [
        rsa(256),
        rsa(512),
        line("ecdsa-sha2-nistp256", &[b"nistp256", &point]),
        line("ecdsa-sha2-nistp384", &[b"nistp384", &point]),
        line("ecdsa-sha2-nistp521", &[b"nistp521", &point]),
        line("sk-ssh-ed25519@openssh.com", &[&[7; 32], b"ssh:"]),
        line(
            "sk-ecdsa-sha2-nistp256@openssh.com",
            &[b"nistp256", &point, b"ssh:"],
        ),
    ] {
        assert_eq!(SshPublicKey::parse(&key).unwrap().as_str(), key);
    }
}

#[test]
fn rejects_weak_forged_or_injected_keys() {
    let body = ED25519.split(' ').nth(1).unwrap();
    let cases = [
        String::new(),
        "ssh-ed25519".into(),
        "ssh-ed25519 not-base64!".into(),
        RSA_1024.into(),
        rsa(255),
        rsa(4096),
        line("ssh-dss", &[&[1; 128]]),
        format!("ssh-rsa {body}"),
        format!("command=\"/bin/sh\" {ED25519}"),
        format!("restrict {ED25519}"),
        format!("{ED25519}\n{ED25519}"),
        format!("{ED25519} a\rb"),
        format!("{ED25519} \0"),
        line("ssh-ed25519", &[&[7; 31]]),
        line("ssh-ed25519", &[&[7; 32], b"extra"]),
        line("ecdsa-sha2-nistp256", &[b"nistp384", &[4; 65]]),
        line("sk-ssh-ed25519@openssh.com", &[&[7; 32]]),
        format!(
            "ssh-ed25519 {}",
            BASE64.encode(&[0xff, 0xff, 0xff, 0xff, 1])
        ),
        format!("{ED25519}{}", " x".repeat(5000)),
    ];
    for input in cases {
        assert!(SshPublicKey::parse(&input).is_err(), "accepted {input:?}");
    }
}
