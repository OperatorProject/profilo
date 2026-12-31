//! Downloading rootfs archives with curl and verifying SHA-256 sums.
//!
//! profilo deliberately shells out to curl(1) instead of linking an HTTP
//! stack: proxies, TLS and certificates then behave exactly as they do for
//! the user's other tools, and `download_program` in config.toml can point
//! at a site-specific fetcher. Downloads are resumed (`-C -`) and land in a
//! temporary file next to the data dir, never directly in an image dir.

use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone)]
pub struct DownloadOpts {
    pub program: String,
    pub verbose: bool,
    pub insecure: bool,
}

impl Default for DownloadOpts {
    fn default() -> Self {
        Self {
            program: "curl".to_string(),
            verbose: false,
            insecure: false,
        }
    }
}

fn base_args(opts: &DownloadOpts) -> Vec<String> {
    let mut args = vec!["-L".to_string(), "--fail".to_string()];
    if opts.verbose {
        args.push("--progress-bar".to_string());
    } else {
        args.push("--silent".to_string());
        args.push("--show-error".to_string());
    }
    if opts.insecure {
        args.push("-k".to_string());
    }
    args
}

/// Download `url` to `dest`, resuming a partial file when possible.
pub fn download(url: &str, dest: &Path, opts: &DownloadOpts) -> Result<()> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    let mut args = base_args(opts);
    args.push("-C".to_string());
    args.push("-".to_string());
    args.push("-o".to_string());
    args.push(dest.display().to_string());
    args.push(url.to_string());
    let status = Command::new(&opts.program)
        .args(&args)
        .status()
        .with_context(|| {
            format!(
                "running {} to download {url} (install curl, or set download_program in config.toml)",
                opts.program
            )
        })?;
    if !status.success() {
        bail!(
            "download of {url} failed ({} exited with {status}); a partial file was kept at {} and will be resumed on retry",
            opts.program,
            dest.display()
        );
    }
    let len = std::fs::metadata(dest)
        .with_context(|| format!("reading downloaded file {}", dest.display()))?
        .len();
    if len == 0 {
        bail!("download of {url} produced an empty file");
    }
    Ok(())
}

/// Fetch a small text resource (a sums file) and return it as text.
pub fn fetch_text(url: &str, opts: &DownloadOpts) -> Result<String> {
    let mut args = base_args(opts);
    args.push(url.to_string());
    let out = Command::new(&opts.program)
        .args(&args)
        .output()
        .with_context(|| {
            format!(
                "running {} to fetch {url} (install curl, or set download_program in config.toml)",
                opts.program
            )
        })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!(
            "fetching {url} failed ({} exited with {}): {err}",
            opts.program,
            out.status
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// SHA-256 of a file, via sha256sum(1).
pub fn sha256_file(path: &Path) -> Result<String> {
    let out = Command::new("sha256sum")
        .arg(path)
        .output()
        .with_context(|| format!("running sha256sum on {} (install coreutils to verify downloads, or pass --no-verify)", path.display()))?;
    if !out.status.success() {
        bail!("sha256sum failed on {}", path.display());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let hex = text
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("could not parse sha256sum output for {}", path.display());
    }
    Ok(hex)
}

/// Fail unless the file at `path` hashes to `expected`.
pub fn verify_sha256(path: &Path, expected: &str, url: &str) -> Result<()> {
    let expected = expected.trim().to_ascii_lowercase();
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        bail!("checksum {expected:?} for {url} is not a SHA-256 hex digest");
    }
    let actual = sha256_file(path)?;
    if actual != expected {
        bail!(
            "checksum mismatch for {url}: expected {expected}, got {actual}; refusing to import a corrupted or tampered download"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::testing::scratch;

    #[test]
    fn sha256_of_known_file() {
        let dir = scratch("sha256");
        let p = dir.join("f.txt");
        std::fs::write(&p, "test\n").unwrap();
        assert_eq!(
            sha256_file(&p).unwrap(),
            "f2ca1bb6c7e907d06dafe4687e579fce76b37e4e93b7605022da52e6ccc26fd2"
        );
        verify_sha256(
            &p,
            "F2CA1BB6C7E907D06DAFE4687E579FCE76B37E4E93B7605022DA52E6CCC26FD2",
            "https://example.invalid/f.txt",
        )
        .unwrap();
        assert!(verify_sha256(&p, &"0".repeat(64), "https://example.invalid/f.txt").is_err());
    }
}
