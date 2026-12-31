//! `image import`, `image list`, `image rm`.

use super::Ctx;
use crate::config::{load_toml, Profile};
use crate::fmt;
use crate::fsutil;
use crate::paths;
use anyhow::{bail, Context as _, Result};
use std::path::Path;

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
                        users.push(
                            entry
                                .file_name()
                                .to_string_lossy()
                                .into_owned(),
                        );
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
