//! `cargo xtask model [--verify]`: fetches the MI-GAN object removal model
//! (ADR-0024) into `target/retouch-model/`, verified against a pinned
//! SHA-256. The model is never committed. Downloads are untrusted data: they
//! land in their own directory (`target/retouch-model-download/`) and only
//! files whose hash matches are copied into the final folder.
//!
//! Uses `curl` and the OS hash tool, like `ffmpeg-bundle`.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

use crate::ffmpeg_bundle::sha256;

/// Commit of `andraniksargsyan/migan` on Hugging Face (the authors'
/// pre-converted MI-GAN 512 Places2 ONNX pipeline; the first upload,
/// `migan.onnx`, because tract cannot translate `migan_pipeline_v2.onnx`).
const REVISION: &str = "406830d0fa60666da0071c342ad2fbc8f30c5c64";
/// (remote name, local name, SHA-256)
const FILES: &[(&str, &str, &str)] = &[
    (
        "migan.onnx",
        "migan.onnx",
        "593eba0b7e04730f1b61c0a3cbca68d97d8d6a7ff5c6a44a7b9d7fcd880fc5ae",
    ),
    (
        "LICENSE",
        "MI-GAN-LICENSE.txt",
        "13348eaaebc0b07b0faf3a92db04e0858737713a917d064b599c87cac05b571f",
    ),
];

fn url(remote: &str) -> String {
    format!("https://huggingface.co/andraniksargsyan/migan/resolve/{REVISION}/{remote}")
}

/// True when `path` exists and hashes to `expected`.
fn valid(path: &Path, expected: &str) -> bool {
    path.is_file() && sha256(path).is_ok_and(|h| h == expected)
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let root = crate::fixtures::workspace_root()?;
    let out = root.join("target/retouch-model");
    let verify_only = args.iter().any(|a| a == "--verify");
    if verify_only {
        for (_, local, hash) in FILES {
            if !valid(&out.join(local), hash) {
                bail!(
                    "{} is missing or does not match the pinned SHA-256",
                    out.join(local).display()
                );
            }
        }
        println!("model in {} verified", out.display());
        return Ok(());
    }
    let download = root.join("target/retouch-model-download");
    std::fs::create_dir_all(&download)?;
    std::fs::create_dir_all(&out)?;
    for (remote, local, hash) in FILES {
        let dest = out.join(local);
        if valid(&dest, hash) {
            continue;
        }
        let tmp = download.join(remote);
        if !valid(&tmp, hash) {
            println!("downloading {}", url(remote));
            let status = Command::new("curl")
                .args(["-sSfL", "--retry", "3", "-o"])
                .arg(&tmp)
                .arg(url(remote))
                .status()
                .context("running curl")?;
            if !status.success() {
                bail!("download failed: {status}");
            }
        }
        let got = sha256(&tmp)?;
        if got != *hash {
            let _ = std::fs::remove_file(&tmp);
            bail!("checksum mismatch for {remote}: {got}, expected {hash}");
        }
        std::fs::copy(&tmp, &dest).with_context(|| format!("copying to {}", dest.display()))?;
    }
    println!("MI-GAN model ready in {}", out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_hashes_are_sha256_hex_and_urls_pin_a_commit() {
        for (_, _, h) in FILES {
            assert_eq!(h.len(), 64);
            assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
        }
        assert_eq!(REVISION.len(), 40);
        assert!(url("x").contains(REVISION));
    }

    #[test]
    fn valid_rejects_missing_and_wrong_files() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("a");
        assert!(!valid(&f, FILES[0].2));
        std::fs::write(&f, b"hello").unwrap();
        assert!(!valid(&f, FILES[0].2));
        // sha256("hello")
        assert!(valid(
            &f,
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        ));
    }
}
