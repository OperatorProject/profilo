//! `image import`, `image pull`, `image catalog`, `image list`, `image rm`.

use super::Ctx;
use crate::catalog::{self, SourceFormat};
use crate::config::{load_toml, Profile};
use crate::download::{self, DownloadOpts};
use crate::fmt;
use crate::fsutil;
use crate::paths;
use anyhow::{bail, Context as _, Result};
use std::path::{Path, PathBuf};

pub fn import(ctx: &Ctx, name: &str, path: &Path, force: bool) -> Result<i32> {
    paths::validate_name(name)?;
    let dst = paths::image_dir(&ctx.data, name);
    if dst.exists() {
        if !force {
            bail!("image {name:?} already exists; pass --force to replace it");
        }
        fsutil::remove_tree(&dst)?;
    }
    let import_result: Result<()> = if path.is_dir() {
        println!("{} importing {} from directory", fmt::dim("::"), name);
        let _ = std::fs::create_dir_all(&ctx.data);
        if !fsutil::supports_reflink(&ctx.data) {
            println!(
                "{} no reflink on {}: the image is stored as one full copy",
                fmt::yellow("note:"),
                ctx.data.display()
            );
        }
        fsutil::copy_tree(path, &dst)
    } else if path.is_file() {
        println!(
            "{} importing {} from tarball (compression auto-detected)",
            fmt::dim("::"),
            name
        );
        fsutil::extract_tar(path, &dst)
    } else {
        bail!("{} is neither a directory nor a file", path.display());
    };
    if let Err(e) = import_result {
        // Leave no partial image behind.
        let _ = fsutil::remove_tree(&dst);
        return Err(e.context(format!(
            "import of {name} failed; nothing was kept (if files were unreadable, often root- or SELinux-protected ones in directory imports, import from a tarball instead)"
        )));
    }
    // Rootfs exports ship files without owner-read (mode-0 /etc/shadow,
    // 0111 sudo, ...). The imported tree is ours; normalize it once so
    // profile copies can read every file.
    fsutil::grant_owner_read(&dst);
    if !dst.join("usr").is_dir() && !dst.join("bin").is_dir() {
        println!(
            "{} {} does not look like an OS rootfs (no /usr or /bin); shells may not work",
            fmt::yellow("note:"),
            dst.display()
        );
    }
    println!(
        "{} imported image {} ({})",
        fmt::green("::"),
        fmt::bold(name),
        fmt::human_bytes(fsutil::du(&dst))
    );
    Ok(0)
}

pub struct PullArgs {
    pub target: String,
    pub name: Option<String>,
    pub force: bool,
    pub no_verify: bool,
    pub sha256: Option<String>,
    pub insecure: bool,
}

pub fn catalog(_ctx: &Ctx) -> Result<i32> {
    println!("{}", catalog::format_catalog());
    Ok(0)
}

/// Extract a downloaded archive into `staging`: OCI archives get their
/// layers applied, plain tarballs are extracted directly. When no format
/// is known (arbitrary URL), the archive listing decides.
fn extract_downloaded(
    archive: &Path,
    staging: &Path,
    scratch: &Path,
    hint: Option<SourceFormat>,
) -> Result<()> {
    match hint {
        Some(SourceFormat::OciDir) => fsutil::extract_oci_archive(archive, staging, scratch),
        Some(SourceFormat::Tar) => fsutil::extract_tar(archive, staging),
        None => {
            let entries = fsutil::tar_list(archive)?;
            let is_oci = entries.iter().any(|e| {
                let e = e.trim_start_matches("./");
                e == "index.json" || e.starts_with("blobs/")
            });
            if is_oci {
                fsutil::extract_oci_archive(archive, staging, scratch)
            } else {
                fsutil::extract_tar(archive, staging)
            }
        }
    }
}

fn looks_like_rootfs(p: &Path) -> bool {
    p.join("usr").is_dir() || p.join("bin").is_dir() || p.join("etc").is_dir()
}

/// Some tarballs nest the rootfs under one top-level directory (Arch's
/// bootstrap ships `root.x86_64/...`). Lift its contents up when the
/// extraction root itself is not a rootfs.
fn flatten_single_top(root: &Path) -> Result<()> {
    if looks_like_rootfs(root) {
        return Ok(());
    }
    let mut children: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root) {
        for entry in rd.flatten() {
            children.push(entry.path());
        }
    }
    if children.len() != 1 {
        return Ok(());
    }
    let inner = &children[0];
    let Ok(md) = std::fs::symlink_metadata(inner) else {
        return Ok(());
    };
    if !md.is_dir() || md.file_type().is_symlink() || !looks_like_rootfs(inner) {
        return Ok(());
    }
    if let Ok(rd) = std::fs::read_dir(inner) {
        for entry in rd.flatten() {
            let child = entry.path();
            let dest = root.join(entry.file_name());
            std::fs::rename(&child, &dest)
                .with_context(|| format!("moving {} into place", child.display()))?;
        }
    }
    let _ = std::fs::remove_dir(inner);
    Ok(())
}

pub fn pull(ctx: &Ctx, args: PullArgs) -> Result<i32> {
    let target = args.target.trim().to_string();
    let program = {
        let p = ctx.cfg.download_program.trim();
        if p.is_empty() {
            "curl".to_string()
        } else {
            p.to_string()
        }
    };
    let opts = DownloadOpts {
        program,
        verbose: ctx.launch.verbose,
        insecure: args.insecure,
    };
    let (url, suggested, hint, sums_url, sums_file): (
        String,
        Option<String>,
        Option<SourceFormat>,
        Option<String>,
        Option<String>,
    ) = if catalog::looks_like_url(&target) {
        let hint = if catalog::url_basename(&target)
            .to_ascii_lowercase()
            .contains(".oci.")
        {
            Some(SourceFormat::OciDir)
        } else {
            None
        };
        (
            target.clone(),
            args.name
                .clone()
                .or_else(|| catalog::infer_image_name(&target)),
            hint,
            None,
            None,
        )
    } else {
        let r = catalog::resolve(&target, catalog::host_arch())?;
        (
            r.url.clone(),
            Some(args.name.clone().unwrap_or(r.name.clone())),
            Some(r.entry.format),
            r.entry.sha256_url.map(|s| s.to_string()),
            r.entry.sha256_file.map(|s| s.to_string()),
        )
    };
    let name = suggested.ok_or_else(|| {
        anyhow::anyhow!("cannot infer an image name from {target:?}; pass --name <image>")
    })?;
    paths::validate_name(&name)?;
    let dst = paths::image_dir(&ctx.data, &name);
    if dst.exists() && !args.force {
        bail!("image {name:?} already exists; pass --force to replace it");
    }
    let file_name = catalog::url_basename(&url);
    if file_name.is_empty() || file_name == "." || file_name == "/" {
        bail!("cannot determine a file name from URL {url:?}");
    }
    let cache_dir = ctx.data.join("cache");
    std::fs::create_dir_all(&cache_dir)
        .with_context(|| format!("creating {}", cache_dir.display()))?;
    let archive = cache_dir.join(file_name);
    println!("{} downloading {url}", fmt::dim("::"));
    download::download(&url, &archive, &opts)?;
    if let Some(expected) = &args.sha256 {
        download::verify_sha256(&archive, expected, &url)?;
        println!("{} verified sha256 (provided)", fmt::green("::"));
    } else if args.no_verify {
        println!(
            "{} note: skipping checksum verification (--no-verify)",
            fmt::yellow("note:")
        );
    } else if let Some(sums) = &sums_url {
        let text = download::fetch_text(sums, &opts).with_context(|| {
            format!("fetching checksums from {sums} (pass --no-verify to skip verification)")
        })?;
        let wanted = sums_file.unwrap_or_else(|| file_name.to_string());
        let expected = catalog::extract_sha256(&text, &wanted)
            .ok_or_else(|| anyhow::anyhow!("no SHA-256 entry for {wanted} in {sums}"))?;
        download::verify_sha256(&archive, &expected, &url)?;
        println!("{} verified sha256 against upstream sums", fmt::green("::"));
    } else {
        println!(
            "{} note: no upstream checksum for this URL; pass --sha256 <hex> to verify the download",
            fmt::yellow("note:")
        );
    }
    let staging = ctx
        .data
        .join(format!(".pull-{}-{}", name, fsutil::unique_id()));
    let scratch = ctx
        .data
        .join(format!(".pull-{}-{}-oci", name, fsutil::unique_id()));
    let cleanup = |staging: &Path, scratch: &Path| {
        let _ = fsutil::remove_tree(staging);
        let _ = fsutil::remove_tree(scratch);
    };
    if let Err(e) = extract_downloaded(&archive, &staging, &scratch, hint)
        .and_then(|()| flatten_single_top(&staging))
    {
        cleanup(&staging, &scratch);
        return Err(e.context(format!(
            "extracting {file_name} into image {name} failed; nothing was kept"
        )));
    }
    if !looks_like_rootfs(&staging) {
        cleanup(&staging, &scratch);
        bail!("downloaded archive does not look like an OS rootfs (no /usr, /bin or /etc after extraction); nothing was kept");
    }
    if !staging.join("usr").is_dir() && !staging.join("bin").is_dir() {
        println!(
            "{} {} does not look like an OS rootfs (no /usr or /bin); shells may not work",
            fmt::yellow("note:"),
            staging.display()
        );
    }
    fsutil::grant_owner_read(&staging);
    std::fs::create_dir_all(paths::images_dir(&ctx.data))
        .with_context(|| format!("creating {}", paths::images_dir(&ctx.data).display()))?;
    if dst.exists() {
        fsutil::remove_tree(&dst)?;
    }
    if let Err(e) = std::fs::rename(&staging, &dst) {
        cleanup(&staging, &scratch);
        return Err(e).with_context(|| format!("installing image {name} at {}", dst.display()));
    }
    let _ = fsutil::remove_tree(&scratch);
    println!(
        "{} pulled image {} ({}) from {url}",
        fmt::green("::"),
        fmt::bold(&name),
        fmt::human_bytes(fsutil::du(&dst))
    );
    Ok(0)
}
pub fn list(ctx: &Ctx) -> Result<i32> {
    let dir = paths::images_dir(&ctx.data);
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .filter_map(|e| e.file_name().into_string().ok())
                .collect()
        })
        .unwrap_or_default();
    if names.is_empty() {
        println!(
            "no images yet; import one with `profilo image import <name> <tarball-or-directory>`"
        );
        return Ok(0);
    }
    names.sort();
    println!("{}", fmt::bold("images:"));
    for n in names {
        let p = paths::image_dir(&ctx.data, &n);
        println!(
            "  {} {:>10}  {}",
            fmt::bold(&n),
            fmt::dim(&fmt::human_bytes(fsutil::du(&p))),
            fmt::dim(&p.display().to_string())
        );
    }
    Ok(0)
}

pub fn rm(ctx: &Ctx, name: &str, force: bool) -> Result<i32> {
    paths::validate_name(name)?;
    let dst = paths::image_dir(&ctx.data, name);
    if !dst.is_dir() {
        bail!("no image named {name:?}");
    }
    if !force {
        let mut users = Vec::new();
        let profiles = paths::profiles_dir(&ctx.data);
        if let Ok(rd) = std::fs::read_dir(&profiles) {
            for entry in rd.flatten() {
                let pdir = entry.path();
                let toml_path = pdir.join("profile.toml");
                if let Ok(p) = load_toml::<Profile>(&toml_path) {
                    if p.image == name {
                        users.push(entry.file_name().to_string_lossy().into_owned());
                    }
                }
            }
        }
        if !users.is_empty() {
            users.sort();
            bail!(
                "image {name:?} is used by profiles: {} (pass --force to remove it anyway)",
                users.join(", ")
            );
        }
    }
    fsutil::remove_tree(&dst).with_context(|| format!("removing {}", dst.display()))?;
    println!("{} removed image {name}", fmt::red("::"));
    Ok(0)
}
