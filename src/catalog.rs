//! Built-in catalog of downloadable distro rootfs tarballs.
//!
//! `profilo image pull fedora` (or `fedora:44`, `ubuntu:24.04`, ...)
//! resolves to one of these entries: an upstream rootfs archive plus,
//! where upstream publishes one, the SHA256SUMS-style file used to verify
//! the download. Fedora's container-base archives are OCI image archives;
//! their (single, plain) layer is extracted as the rootfs. Arch's
//! bootstrap tarball nests the rootfs under `root.x86_64/`, which pull
//! flattens after extraction.

use anyhow::{bail, Result};

/// How an archive's contents become a rootfs tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceFormat {
    /// The tarball itself is the rootfs (possibly under one top-level dir).
    Tar,
    /// An OCI image archive (`blobs/sha256/...` + `index.json`); layers are
    /// applied in order, whiteouts honored.
    OciDir,
}

#[derive(Debug, Clone)]
pub struct CatalogEntry {
    pub distro: &'static str,
    pub version: &'static str,
    /// Tarball URL for x86_64/amd64.
    pub url: &'static str,
    /// Tarball URL for aarch64/arm64, when upstream publishes one.
    pub url_aarch64: Option<&'static str>,
    /// URL of the sums file (SHA256SUMS, Fedora CHECKSUM, Alpine `.sha256`).
    pub sha256_url: Option<&'static str>,
    /// Basename to look up in the sums file; `None` infers it from `url`.
    pub sha256_file: Option<&'static str>,
    pub format: SourceFormat,
    pub default: bool,
}

#[derive(Debug, Clone)]
pub struct Resolved {
    pub entry: CatalogEntry,
    pub url: String,
    /// Suggested image name when --name is not given.
    pub name: String,
}

const FEDORA_SUMS_45: &str = "https://dl.fedoraproject.org/pub/fedora/linux/releases/45/Container/x86_64/images/Fedora-Container-45-1.4-x86_64-CHECKSUM";
const FEDORA_SUMS_44: &str = "https://dl.fedoraproject.org/pub/fedora/linux/releases/44/Container/x86_64/images/Fedora-Container-44-1.7-x86_64-CHECKSUM";
const FEDORA_SUMS_43: &str = "https://dl.fedoraproject.org/pub/fedora/linux/releases/43/Container/x86_64/images/Fedora-Container-43-1.6-x86_64-CHECKSUM";

pub static CATALOG: &[CatalogEntry] = &[
    // Fedora: Container Base (OCI archives). Older releases moved to the
    // archive mirror with the same layout.
    CatalogEntry {
        distro: "fedora",
        version: "45",
        url: "https://dl.fedoraproject.org/pub/fedora/linux/releases/45/Container/x86_64/images/Fedora-Container-Base-Generic-45-1.4.x86_64.oci.tar.xz",
        url_aarch64: None,
        sha256_url: Some(FEDORA_SUMS_45),
        sha256_file: None,
        format: SourceFormat::OciDir,
        default: true,
    },
    CatalogEntry {
        distro: "fedora",
        version: "44",
        url: "https://dl.fedoraproject.org/pub/fedora/linux/releases/44/Container/x86_64/images/Fedora-Container-Base-Generic-44-1.7.x86_64.oci.tar.xz",
        url_aarch64: None,
        sha256_url: Some(FEDORA_SUMS_44),
        sha256_file: None,
        format: SourceFormat::OciDir,
        default: false,
    },
    CatalogEntry {
        distro: "fedora",
        version: "43",
        url: "https://dl.fedoraproject.org/pub/fedora/linux/releases/43/Container/x86_64/images/Fedora-Container-Base-Generic-43-1.6.x86_64.oci.tar.xz",
        url_aarch64: None,
        sha256_url: Some(FEDORA_SUMS_43),
        sha256_file: None,
        format: SourceFormat::OciDir,
        default: false,
    },
    CatalogEntry {
        distro: "fedora",
        version: "42",
        url: "https://archives.fedoraproject.org/pub/archive/fedora/linux/releases/42/Container/x86_64/images/Fedora-Container-Base-Generic-42-1.1.x86_64.oci.tar.xz",
        url_aarch64: None,
        sha256_url: Some("https://archives.fedoraproject.org/pub/archive/fedora/linux/releases/42/Container/x86_64/images/Fedora-Container-42-1.1-x86_64-CHECKSUM"),
        sha256_file: None,
        format: SourceFormat::OciDir,
        default: false,
    },
    CatalogEntry {
        distro: "fedora",
        version: "41",
        url: "https://archives.fedoraproject.org/pub/archive/fedora/linux/releases/41/Container/x86_64/images/Fedora-Container-Base-Generic-41-1.4.x86_64.oci.tar.xz",
        url_aarch64: None,
        sha256_url: Some("https://archives.fedoraproject.org/pub/archive/fedora/linux/releases/41/Container/x86_64/images/Fedora-Container-41-1.4-x86_64-CHECKSUM"),
        sha256_file: None,
        format: SourceFormat::OciDir,
        default: false,
    },
    CatalogEntry {
        distro: "fedora",
        version: "40",
        url: "https://archives.fedoraproject.org/pub/archive/fedora/linux/releases/40/Container/x86_64/images/Fedora-Container-Base-Generic.x86_64-40-1.14.oci.tar.xz",
        url_aarch64: None,
        sha256_url: Some("https://archives.fedoraproject.org/pub/archive/fedora/linux/releases/40/Container/x86_64/images/Fedora-Container-40-1.14-x86_64-CHECKSUM"),
        sha256_file: None,
        format: SourceFormat::OciDir,
        default: false,
    },
    // Ubuntu: ubuntu-base rootfs tarballs.
    CatalogEntry {
        distro: "ubuntu",
        version: "24.04",
        url: "https://cdimage.ubuntu.com/ubuntu-base/releases/noble/release/ubuntu-base-24.04.4-base-amd64.tar.gz",
        url_aarch64: Some("https://cdimage.ubuntu.com/ubuntu-base/releases/noble/release/ubuntu-base-24.04.4-base-arm64.tar.gz"),
        sha256_url: Some("https://cdimage.ubuntu.com/ubuntu-base/releases/noble/release/SHA256SUMS"),
        sha256_file: None,
        format: SourceFormat::Tar,
        default: true,
    },
    CatalogEntry {
        distro: "ubuntu",
        version: "22.04",
        url: "https://cdimage.ubuntu.com/ubuntu-base/releases/jammy/release/ubuntu-base-22.04.5-base-amd64.tar.gz",
        url_aarch64: Some("https://cdimage.ubuntu.com/ubuntu-base/releases/jammy/release/ubuntu-base-22.04.5-base-arm64.tar.gz"),
        sha256_url: Some("https://cdimage.ubuntu.com/ubuntu-base/releases/jammy/release/SHA256SUMS"),
        sha256_file: None,
        format: SourceFormat::Tar,
        default: false,
    },
    // Alpine: minirootfs tarballs (user entries are `./`-prefixed).
    CatalogEntry {
        distro: "alpine",
        version: "3.22",
        url: "https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/x86_64/alpine-minirootfs-3.22.1-x86_64.tar.gz",
        url_aarch64: Some("https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/aarch64/alpine-minirootfs-3.22.1-aarch64.tar.gz"),
        sha256_url: Some("https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/x86_64/alpine-minirootfs-3.22.1-x86_64.tar.gz.sha256"),
        sha256_file: None,
        format: SourceFormat::Tar,
        default: true,
    },
    CatalogEntry {
        distro: "alpine",
        version: "3.21",
        url: "https://dl-cdn.alpinelinux.org/alpine/v3.21/releases/x86_64/alpine-minirootfs-3.21.3-x86_64.tar.gz",
        url_aarch64: Some("https://dl-cdn.alpinelinux.org/alpine/v3.21/releases/aarch64/alpine-minirootfs-3.21.3-aarch64.tar.gz"),
        sha256_url: Some("https://dl-cdn.alpinelinux.org/alpine/v3.21/releases/x86_64/alpine-minirootfs-3.21.3-x86_64.tar.gz.sha256"),
        sha256_file: None,
        format: SourceFormat::Tar,
        default: false,
    },
    // Arch: bootstrap tarball; the rootfs lives under root.x86_64/.
    CatalogEntry {
        distro: "arch",
        version: "latest",
        url: "https://geo.mirror.pkgbuild.com/iso/latest/archlinux-bootstrap-x86_64.tar.zst",
        url_aarch64: None,
        sha256_url: Some("https://geo.mirror.pkgbuild.com/iso/latest/sha256sums.txt"),
        sha256_file: Some("archlinux-bootstrap-x86_64.tar.zst"),
        format: SourceFormat::Tar,
        default: true,
    },
];

/// Distro names in catalog order, without duplicates.
pub fn distros() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for e in CATALOG {
        if !out.contains(&e.distro) {
            out.push(e.distro);
        }
    }
    out
}

/// All catalog versions of one distro.
pub fn versions(distro: &str) -> Vec<&'static str> {
    CATALOG
        .iter()
        .filter(|e| e.distro == distro)
        .map(|e| e.version)
        .collect()
}

/// Human-readable catalog listing (`profilo image catalog`).
pub fn format_catalog() -> String {
    let mut s =
        String::from("known distro roots (use `profilo image pull <distro>[:<version>]`):\n");
    for d in distros() {
        let vers: Vec<String> = CATALOG
            .iter()
            .filter(|e| e.distro == d)
            .map(|e| {
                if e.default {
                    format!("{} (default)", e.version)
                } else {
                    e.version.to_string()
                }
            })
            .collect();
        s.push_str(&format!("  {}: {}\n", d, vers.join(", ")));
    }
    s.push_str("Any rootfs tarball URL also works: `profilo image pull <url> [--name <image>]`");
    s
}

/// Map a host architecture (`uname -m`) to a catalog URL flavor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
    Other,
}

pub fn arch_from_str(machine: &str) -> Arch {
    match machine {
        "x86_64" | "amd64" => Arch::X86_64,
        "aarch64" | "arm64" => Arch::Aarch64,
        _ => Arch::Other,
    }
}

pub fn host_arch() -> Arch {
    arch_from_str(std::env::consts::ARCH)
}

/// Resolve a `distro[:version]` spec against the catalog.
pub fn resolve(spec: &str, arch: Arch) -> Result<Resolved> {
    let spec = spec.trim();
    if spec.is_empty() {
        bail!("empty image spec; expected a distro like `fedora` or a tarball URL");
    }
    let (distro, version) = match spec.split_once(':') {
        Some((d, v)) => (d.trim().to_ascii_lowercase(), Some(v.trim().to_string())),
        None => (spec.to_ascii_lowercase(), None),
    };
    if distro.is_empty() || distro.contains(['/', '\\']) {
        bail!(
            "unknown distro {spec:?}; expected one of: {}; or pull a tarball by URL",
            distros().join(", ")
        );
    }
    let entries: Vec<&CatalogEntry> = CATALOG.iter().filter(|e| e.distro == distro).collect();
    if entries.is_empty() {
        bail!(
            "unknown distro {distro:?}; known distros: {}; or pull a tarball by URL: profilo image pull <url> --name <image>",
            distros().join(", ")
        );
    }
    let wanted: &str = match &version {
        Some(v) if !v.is_empty() => v.as_str(),
        _ => entries
            .iter()
            .find(|e| e.default)
            .map(|e| e.version)
            .unwrap_or(entries[0].version),
    };
    let entry = entries
        .iter()
        .find(|e| e.version == wanted)
        .copied()
        .ok_or_else(|| {
            anyhow::anyhow!(
                "no {distro} rootfs for version {wanted:?}; known versions: {}",
                versions(&distro).join(", ")
            )
        })?;
    let url = match arch {
        Arch::Aarch64 => entry.url_aarch64.ok_or_else(|| {
            anyhow::anyhow!(
                "catalog has no aarch64 tarball for {}:{}; pass a tarball URL instead: profilo image pull <url> --name <image>",
                entry.distro, entry.version
            )
        })?,
        // x86_64 and anything else get the primary (x86_64) URL: on an
        // exotic host the sanity check after extraction rejects garbage.
        Arch::X86_64 | Arch::Other => entry.url,
    };
    let name = if version.as_deref().unwrap_or("").is_empty() || wanted == "latest" {
        entry.distro.to_string()
    } else {
        format!("{}-{}", entry.distro, entry.version)
    };
    Ok(Resolved {
        entry: entry.clone(),
        url: url.to_string(),
        name,
    })
}

pub fn url_basename(url: &str) -> &str {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether a pull target is a URL rather than a catalog spec.
pub fn looks_like_url(target: &str) -> bool {
    let t = target.trim();
    t.starts_with("http://") || t.starts_with("https://") || t.starts_with("file://")
}

/// Find the SHA-256 for `file` in sums text. Handles SHA256SUMS lines
/// (`<hex>  <file>`), Fedora's CHECKSUM (`SHA256 (<file>) = <hex>`), and
/// Alpine's single-line `.sha256` sidecars.
pub fn extract_sha256(text: &str, file: &str) -> Option<String> {
    for line in text.lines() {
        if !line.contains(file) {
            continue;
        }
        for tok in line.split_whitespace() {
            let tok = tok.trim_matches(|c| c == '(' || c == ')' || c == '=' || c == '*');
            if tok.len() == 64 && tok.chars().all(|c| c.is_ascii_hexdigit()) {
                return Some(tok.to_ascii_lowercase());
            }
        }
    }
    None
}

/// Suggest an image name for an arbitrary tarball URL. Returns `None` when
/// nothing sane can be inferred (the caller then asks for --name).
pub fn infer_image_name(url: &str) -> Option<String> {
    let mut base = url_basename(url).to_ascii_lowercase();
    // Strip archive extensions, possibly stacked (.oci.tar.xz).
    loop {
        let stripped = [
            ".oci.tar.xz",
            ".oci.tar.zst",
            ".oci.tar.gz",
            ".tar.xz",
            ".tar.zst",
            ".tar.gz",
            ".tar.bz2",
            ".tbz2",
            ".tgz",
            ".txz",
            ".tar",
        ]
        .iter()
        .find_map(|ext| base.strip_suffix(ext).map(|s| s.to_string()));
        match stripped {
            Some(s) => base = s,
            None => break,
        }
    }
    // Strip architecture suffixes.
    loop {
        let stripped = [
            "-x86_64", "-amd64", "-aarch64", "-arm64", "-armhf", "-armv7l", "-ppc64el", "-s390x",
            "-riscv64", ".x86_64", ".aarch64",
        ]
        .iter()
        .find_map(|suf| base.strip_suffix(suf).map(|s| s.to_string()));
        match stripped {
            Some(s) => base = s,
            None => break,
        }
    }
    let candidate: Option<String> = if base.starts_with("fedora") {
        // Fedora-Container-Base-Generic-43-1.6 -> fedora-43
        base.split('-')
            .find(|tok| !tok.is_empty() && tok.chars().all(|c| c.is_ascii_digit()))
            .map(|n| format!("fedora-{n}"))
            .or_else(|| Some("fedora".to_string()))
    } else if let Some(rest) = base.strip_prefix("ubuntu-base-") {
        // ubuntu-base-24.04.4 -> ubuntu-24.04
        let ver: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let ver = two_component_version(&ver);
        if ver.is_empty() {
            None
        } else {
            Some(format!("ubuntu-{ver}"))
        }
    } else if let Some(rest) = base.strip_prefix("alpine-minirootfs-") {
        let ver = two_component_version(&rest);
        if ver.is_empty() {
            None
        } else {
            Some(format!("alpine-{ver}"))
        }
    } else if base == "archlinux-bootstrap" || base.starts_with("archlinux-bootstrap-") {
        Some("arch".to_string())
    } else if base == "debian-installer" || base.starts_with("debian-") {
        base.split('-')
            .find(|tok| !tok.is_empty() && tok.chars().all(|c| c.is_ascii_digit()))
            .map(|n| format!("debian-{n}"))
            .or_else(|| Some("debian".to_string()))
    } else {
        let mut s = base.clone();
        for suf in ["-minirootfs", "-rootfs", "-bootstrap", "-minimal", "-base"] {
            if let Some(x) = s.strip_suffix(suf) {
                s = x.to_string();
            }
        }
        // Drop one trailing .N from a three-part version (24.04.4 -> 24.04)
        // but keep two-part versions intact.
        if let Some(idx) = s.rfind('.') {
            let (head, tail) = s.split_at(idx);
            let tail = &tail[1..];
            if !tail.is_empty()
                && tail.chars().all(|c| c.is_ascii_digit())
                && head
                    .rsplit('-')
                    .next()
                    .is_some_and(|last| last.contains('.'))
            {
                s = head.to_string();
            }
        }
        Some(s)
    };
    let name = candidate?;
    if name.is_empty() || crate::paths::validate_name(&name).is_err() {
        return None;
    }
    Some(name)
}

/// "24.04.4" -> "24.04"; "3.22.1" -> "3.22"; "43" -> "43".
fn two_component_version(v: &str) -> String {
    let mut parts = v.split('.');
    match (parts.next(), parts.next()) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => format!("{a}.{b}"),
        (Some(a), _) => a.to_string(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_defaults_and_explicit() {
        let r = resolve("fedora", Arch::X86_64).unwrap();
        assert_eq!(r.entry.version, "45");
        assert_eq!(r.name, "fedora");
        assert!(
            r.url.contains("Fedora-Container-Base-Generic-45"),
            "{}",
            r.url
        );
        assert_eq!(r.entry.format, SourceFormat::OciDir);

        let r = resolve("fedora:44", Arch::X86_64).unwrap();
        assert_eq!(r.name, "fedora-44");

        let r = resolve("Ubuntu:22.04", Arch::X86_64).unwrap();
        assert_eq!(r.name, "ubuntu-22.04");
        assert!(r.url.contains("ubuntu-base-22.04.5"), "{}", r.url);

        let r = resolve("arch", Arch::X86_64).unwrap();
        assert_eq!(r.name, "arch");
        assert!(r.url.ends_with("archlinux-bootstrap-x86_64.tar.zst"));
    }

    #[test]
    fn resolve_unknown() {
        let e = resolve("plan9", Arch::X86_64).unwrap_err().to_string();
        assert!(e.contains("fedora"), "{e}");
        let e = resolve("fedora:99", Arch::X86_64).unwrap_err().to_string();
        assert!(e.contains("45"), "{e}");
        assert!(resolve("fedora:45", Arch::Aarch64).is_err());
        let r = resolve("ubuntu", Arch::Aarch64).unwrap();
        assert!(r.url.contains("arm64"), "{}", r.url);
    }

    #[test]
    fn sums_parsing() {
        let sums = "abc123  ubuntu-base-24.04.4-base-amd64.tar.gz\n";
        assert_eq!(
            extract_sha256(sums, "ubuntu-base-24.04.4-base-amd64.tar.gz"),
            None
        ); // too short
        let hex = "a".repeat(64);
        let sums = format!("{hex} *ubuntu-base-24.04.4-base-amd64.tar.gz\n");
        assert_eq!(
            extract_sha256(&sums, "ubuntu-base-24.04.4-base-amd64.tar.gz").as_deref(),
            Some(hex.as_str())
        );
        let fedora =
            format!("SHA256 (Fedora-Container-Base-Generic-45-1.4.x86_64.oci.tar.xz) = {hex}\n");
        assert_eq!(
            extract_sha256(
                &fedora,
                "Fedora-Container-Base-Generic-45-1.4.x86_64.oci.tar.xz"
            )
            .as_deref(),
            Some(hex.as_str())
        );
    }

    #[test]
    fn infer_names() {
        assert_eq!(
            infer_image_name("https://dl.fedoraproject.org/pub/fedora/linux/releases/45/Container/x86_64/images/Fedora-Container-Base-Generic-45-1.4.x86_64.oci.tar.xz").as_deref(),
            Some("fedora-45")
        );
        assert_eq!(
            infer_image_name("https://cdimage.ubuntu.com/ubuntu-base/releases/noble/release/ubuntu-base-24.04.4-base-amd64.tar.gz").as_deref(),
            Some("ubuntu-24.04")
        );
        assert_eq!(
            infer_image_name("https://dl-cdn.alpinelinux.org/alpine/v3.22/releases/x86_64/alpine-minirootfs-3.22.1-x86_64.tar.gz").as_deref(),
            Some("alpine-3.22")
        );
        assert_eq!(
            infer_image_name(
                "https://geo.mirror.pkgbuild.com/iso/latest/archlinux-bootstrap-x86_64.tar.zst"
            )
            .as_deref(),
            Some("arch")
        );
        assert_eq!(
            infer_image_name("https://example.com/rootfs.tar.xz").as_deref(),
            Some("rootfs")
        );
    }

    #[test]
    fn catalog_is_well_formed() {
        for e in CATALOG {
            assert!(e.url.starts_with("https://"), "{}", e.url);
            assert!(!url_basename(e.url).is_empty());
        }
        assert!(format_catalog().contains("fedora:"));
        assert!(format_catalog().contains("arch:"));
    }
}
