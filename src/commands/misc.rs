//! `rm`, `clone`, `home`, `gc`, `completions`.

use super::Ctx;
use crate::config::{load_toml, save_toml, Persistence, Profile};
use crate::fmt;
use crate::fsutil;
use crate::paths;
use crate::session::{self, Lock};
use anyhow::{bail, Context as _, Result};

pub fn rm(ctx: &Ctx, names: &[String]) -> Result<i32> {
    if names.is_empty() {
        bail!("rm needs at least one profile name");
    }
    for name in names {
        paths::validate_name(name)?;
        let pdir = paths::profile_dir(&ctx.data, name);
        if !pdir.is_dir() {
            bail!("no profile named {name:?}");
        }
        // Hold the lock across the removal so no shell can start mid-delete.
        let _guard = match Lock::try_acquire(&paths::profile_lock(&ctx.data, name))? {
            Some(l) => l,
            None => bail!("{name} is running; close its profilo shells first"),
        };
        fsutil::remove_tree(&pdir)?;
        println!("{} removed profile {name}", fmt::red("::"));
    }
    Ok(0)
}

pub fn clone(ctx: &Ctx, src: &str, dst: &str) -> Result<i32> {
    paths::validate_name(src)?;
    paths::validate_name(dst)?;
    let sdir = paths::profile_dir(&ctx.data, src);
    if !sdir.is_dir() {
        bail!("no profile named {src:?}");
    }
    let ddir = paths::profile_dir(&ctx.data, dst);
    if ddir.exists() {
        bail!("profile {dst:?} already exists");
    }
    let _guard = match Lock::try_acquire(&paths::profile_lock(&ctx.data, src))? {
        Some(l) => l,
        None => bail!("{src} is running; close its profilo shells first"),
    };
    let profile: Profile = load_toml(&paths::profile_toml(&ctx.data, src))
        .with_context(|| format!("profile {src:?} is unreadable"))?;
    ctx.require_image(&profile.image)?;

    // Cloning a reflink profile means copying its rootfs; refuse to plain-copy.
    if profile.persistence() == Persistence::Reflink && !fsutil::supports_reflink(&ctx.data) {
        bail!(
            "cloning {src:?} would plain-copy its rootfs: {} has no reflink support; recreate the profile with overlay persistence instead",
            ctx.data.display()
        );
    }
    match profile.persistence() {
        Persistence::Reflink => {
            fsutil::copy_tree(&sdir.join("root"), &ddir.join("root"))?;
        }
        Persistence::Overlay => {
            fsutil::copy_tree(&sdir.join("overlays"), &ddir.join("overlays"))?;
        }
    }
    fsutil::copy_tree(&sdir.join("home"), &ddir.join("home"))?;
    let mut p2 = profile;
    p2.created = fmt::now_secs();
    save_toml(&paths::profile_toml(&ctx.data, dst), &p2)?;
    println!("{} cloned {src} -> {dst}", fmt::green("::"));
    Ok(0)
}

pub fn home(ctx: &Ctx, name: &str) -> Result<i32> {
    paths::validate_name(name)?;
    if !paths::profile_toml(&ctx.data, name).is_file() {
        bail!("no profile named {name:?}");
    }
    println!(
        "{}",
        paths::profile_home_dir(&ctx.data, name).display()
    );
    Ok(0)
}

pub fn gc(ctx: &Ctx, age: Option<u64>) -> Result<i32> {
    let age = age.unwrap_or(ctx.cfg.session_gc_age);
    let removed = session::gc_sessions(&paths::sessions_dir(&ctx.runtime), age)?;
    println!(
        "{} collected {removed} stale session(s) (older than {age}s)",
        fmt::dim("::")
    );
    Ok(0)
}

pub fn completions(shell: clap_complete::Shell) -> Result<i32> {
    use clap::CommandFactory;
    let mut cmd = crate::cli::Cli::command();
    clap_complete::generate(shell, &mut cmd, "profilo", &mut std::io::stdout());
    Ok(0)
}
