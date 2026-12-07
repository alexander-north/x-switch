//! Update trust checks. Platform-independent so the release signer (`examples/sign.rs`) shares
//! exactly the code that installed copies use to decide whether to run a downloaded installer.

use minisign_verify::{PublicKey, Signature};

/// Minisign public key for release installers. The private half lives only in the repository's
/// `release` environment secret; see docs/RELEASING.md before changing this.
pub const PUBLIC_KEY: &str = "RWSrw5VvC1pXOMOWLDiNwUqYHBBRhlQihNAkn2Etl+4r53uxCedLrOCs";

/// The file name every release installer must have.
pub fn installer_name(version: &str) -> String {
    format!("x-switch_{version}_x64-setup.exe")
}

/// The signed comment that ties a signature to one version, so an old, validly signed
/// installer cannot be served as a newer release.
pub fn trusted_comment(version: &str) -> String {
    format!("version:{version}\tfile:{}", installer_name(version))
}

/// Parse a plain `major.minor.patch` version. Anything else is rejected.
pub fn parse_version(text: &str) -> Option<(u32, u32, u32)> {
    let mut parts = text.split('.').map(|part| {
        (!part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<u32>().ok())
            .flatten()
    });
    let version = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(version)
}

/// Whether `candidate` is a strictly newer version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(candidate), Some(current)) => candidate > current,
        _ => false,
    }
}

/// Check that `installer` was signed by the holder of `public_key` as release `version`.
pub fn verify_installer(
    public_key: &str,
    installer: &[u8],
    signature: &str,
    version: &str,
) -> Result<(), String> {
    let key = PublicKey::from_base64(public_key).map_err(|e| format!("bad public key: {e}"))?;
    let signature =
        Signature::decode(signature).map_err(|e| format!("unreadable signature: {e}"))?;
    key.verify(installer, &signature, false)
        .map_err(|e| format!("signature does not match the installer: {e}"))?;
    // `verify` also authenticates the trusted comment, so it can be relied on here.
    if signature.trusted_comment() != trusted_comment(version) {
        return Err(format!(
            "signature is for a different release (\"{}\")",
            signature.trusted_comment()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn sign(pair: &minisign::KeyPair, data: &[u8], version: &str) -> String {
        minisign::sign(
            None,
            &pair.sk,
            Cursor::new(data),
            Some(&trusted_comment(version)),
            None,
        )
        .unwrap()
        .to_string()
    }

    fn public(pair: &minisign::KeyPair) -> String {
        pair.pk
            .to_box()
            .unwrap()
            .to_string()
            .lines()
            .last()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn accepts_only_the_signed_bytes_version_and_key() {
        let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let other = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let data = b"installer bytes";
        let signature = sign(&pair, data, "0.1.7");

        assert_eq!(
            verify_installer(&public(&pair), data, &signature, "0.1.7"),
            Ok(())
        );
        assert!(
            verify_installer(&public(&pair), b"installer bytez", &signature, "0.1.7")
                .unwrap_err()
                .contains("does not match")
        );
        assert!(verify_installer(&public(&pair), data, &signature, "0.1.8")
            .unwrap_err()
            .contains("different release"));
        assert!(verify_installer(&public(&other), data, &signature, "0.1.7").is_err());
        assert!(verify_installer(&public(&pair), data, "not a signature", "0.1.7").is_err());
    }

    #[test]
    fn committed_public_key_is_well_formed() {
        PublicKey::from_base64(PUBLIC_KEY).expect("PUBLIC_KEY must be a minisign public key");
    }

    #[test]
    fn versions_compare_numerically_and_reject_anything_unusual() {
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(is_newer("0.2.0", "0.1.65535"));
        assert!(is_newer("1.0.0", "0.9.9"));
        assert!(!is_newer("0.1.9", "0.1.9"));
        assert!(!is_newer("0.1.8", "0.1.9"));
        for odd in [
            "",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1.2.-3",
            "v1.2.3",
            "1.2.3-rc1",
            "1..3",
            "+1.2.3",
        ] {
            assert_eq!(parse_version(odd), None, "{odd}");
            assert!(!is_newer(odd, "0.0.1"), "{odd}");
        }
        assert_eq!(parse_version("0.1.7"), Some((0, 1, 7)));
    }
}
