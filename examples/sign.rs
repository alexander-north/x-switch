//! Release signing tool, run by CI (see docs/RELEASING.md).
//!
//! ```text
//! sign generate <secret-key-file>          create a keypair; prints the public key
//! sign sign <installer> --version <v>      write <installer>.sig using XSWITCH_SIGNING_KEY
//! sign verify <installer> --version <v>    check <installer>.sig as an installed copy would
//! ```

#[allow(dead_code)]
#[path = "../src/verify.rs"]
mod verify;

use std::fs::{self, File};
use std::process::ExitCode;
use std::{env, error::Error};

const KEY_VARIABLE: &str = "XSWITCH_SIGNING_KEY";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        ["generate", path] => generate(path),
        ["sign", installer, "--version", version] => sign(installer, version),
        ["verify", installer, "--version", version] => verify(installer, version),
        _ => {
            Err("usage: sign generate <file> | sign (sign|verify) <installer> --version <v>".into())
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn generate(path: &str) -> Result<(), Box<dyn Error>> {
    // The key is unencrypted: CI reads it from a secret with no one there to type a password.
    let pair = minisign::KeyPair::generate_unencrypted_keypair()?;
    let secret = pair
        .sk
        .to_box(Some("x-switch update signing key"))?
        .to_string();
    // `create_new` refuses to overwrite: replacing a key in use would strand every install.
    let mut file = File::options().write(true).create_new(true).open(path)?;
    std::io::Write::write_all(&mut file, secret.as_bytes())?;
    let public = pair.pk.to_box()?.to_string();
    println!("{}", public.lines().last().unwrap_or_default());
    Ok(())
}

fn check_inputs(installer: &str, version: &str) -> Result<(), Box<dyn Error>> {
    if verify::parse_version(version).is_none() {
        return Err(format!("\"{version}\" is not a major.minor.patch version").into());
    }
    let name = std::path::Path::new(installer)
        .file_name()
        .and_then(|n| n.to_str());
    if name != Some(verify::installer_name(version).as_str()) {
        return Err(format!(
            "installer must be named {}",
            verify::installer_name(version)
        )
        .into());
    }
    Ok(())
}

fn sign(installer: &str, version: &str) -> Result<(), Box<dyn Error>> {
    check_inputs(installer, version)?;
    let key = env::var(KEY_VARIABLE).map_err(|_| format!("{KEY_VARIABLE} is not set"))?;
    let key = minisign::SecretKeyBox::from_string(key.trim())?.into_unencrypted_secret_key()?;
    let signature = minisign::sign(
        None,
        &key,
        File::open(installer)?,
        Some(&verify::trusted_comment(version)),
        Some("x-switch update signature"),
    )?;
    fs::write(format!("{installer}.sig"), signature.to_string())?;
    Ok(())
}

fn verify(installer: &str, version: &str) -> Result<(), Box<dyn Error>> {
    check_inputs(installer, version)?;
    let signature = fs::read_to_string(format!("{installer}.sig"))?;
    verify::verify_installer(
        verify::PUBLIC_KEY,
        &fs::read(installer)?,
        &signature,
        version,
    )?;
    println!("{installer} is signed for {version} by the committed public key");
    Ok(())
}
