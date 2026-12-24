//! Signs a release, so that the copies of Beak that are in use take it for one. The key is in the
//! Keychain of whoever makes the releases, and the app has only the public part of it.
use std::error::Error;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use data_encoding::BASE64;
use rune_update::packaging::manifest::{
    Ed25519Keypair, ManifestBuildInput, TargetArtifactInput, build_and_sign_manifest,
    generate_keypair, sha256_reader,
};
use rune_update::zeroize::Zeroizing;
use security_framework::passwords::{get_generic_password, set_generic_password};

const SERVICE: &str = "Beak Update Signing";
const PUBLIC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../beak/update.pub");
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Goes up with every version, for copies of Beak to refuse one that was replaced since.
fn sequence(version: &str) -> Option<u64> {
    let mut parts = version.split('.').map(|n| n.parse::<u64>().ok());
    let mut next = || parts.next().flatten().filter(|n| *n < 1000);
    let all = next()? * 1_000_000 + next()? * 1000 + next()?;
    (parts.next().is_none() && all > 0).then_some(all)
}

fn make_key() -> Result<(), Box<dyn Error>> {
    // First, because no copy of Beak would take an update signed with another key.
    let mut file = File::create_new(PUBLIC).map_err(|e| format!("{PUBLIC}: {e}"))?;
    let key = generate_keypair()?;
    let public = key.public_key_hex();
    let kept = set_generic_password(SERVICE, &public, key.secret_key_base64().as_bytes());
    if let Err(e) = kept {
        fs::remove_file(PUBLIC)?;
        return Err(e.into());
    }
    writeln!(file, "{public}")?;
    println!("The key {public} is in the Keychain, as \u{201c}{SERVICE}\u{201d}");
    Ok(())
}

fn key() -> Result<Ed25519Keypair, Box<dyn Error>> {
    let public = fs::read_to_string(PUBLIC)?;
    let secret = get_generic_password(SERVICE, public.trim())?;
    let secret: [u8; 32] = BASE64.decode(&secret)?.as_slice().try_into()?;
    let key = Ed25519Keypair::from_secret(Zeroizing::new(secret));
    if key.public_key_hex() != public.trim() {
        return Err("The key in the Keychain is not that of update.pub".into());
    }
    Ok(key)
}

fn sign(folder: &Path) -> Result<(), Box<dyn Error>> {
    let name = format!("Beak-{VERSION}.zip");
    let mut zip = File::open(folder.join(&name)).map_err(|e| format!("{name}: {e}"))?;
    let (size, checksum) = sha256_reader(&mut zip)?;
    let input = ManifestBuildInput {
        app: "beak".to_owned(),
        artifact: "desktop".to_owned(),
        channel: "stable".to_owned(),
        sequence: sequence(VERSION).ok_or("This is not a version to release")?,
        version: VERSION.to_owned(),
        rollout_percent: 100,
        required: false,
        notes: None,
        targets: vec![TargetArtifactInput {
            target_key: "darwin-aarch64".to_owned(),
            url: format!("https://github.com/adamgrav/beak/releases/download/v{VERSION}/{name}"),
            size,
            checksum,
            patches: Vec::new(),
        }],
    };
    let manifest = build_and_sign_manifest(&input, Some(key()?.secret_key()))?;
    fs::write(folder.join("latest.json"), manifest)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["init"] => make_key(),
        ["sign", folder] => sign(Path::new(folder)),
        _ => Err("Usage: update-sign init | sign FOLDER".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::sequence;

    #[test]
    fn versions_in_order() {
        let of = |v| sequence(v);
        assert!(of("0.1.0") < of("0.1.1") && of("0.1.99") < of("0.2.0"));
        assert!(of("0.99.9") < of("1.0.0"));
        for wrong in ["0.0.0", "1.2", "1.2.3.4", "1.2.3-beta", "1.1000.0"] {
            assert_eq!(of(wrong), None, "{wrong}");
        }
    }
}
