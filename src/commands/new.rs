//! `new`, `new-template`, `rm-template`.

use super::Ctx;
use super::shell::{ensure_overlay_uppers, parse_env_pairs};
use crate::config::{load_toml, save_toml, Effective, Persistence, Profile, Template};
use crate::fmt;
use crate::fsutil;
use crate::launch::{self, Console, LaunchSpec, Rootfs};
use crate::paths;
use crate::session;
use anyhow::{bail, Context as _, Result};

pub struct NewArgs {
    pub name: String,
    pub template: Option<String>,
    pub image: Option<String>,
    pub user: Option<String>,
    pub shell: Option<String>,
    pub persistence: Option<String>,
    pub binds: Vec<String>,
    pub binds_ro: Vec<String>,
    pub setenv: Vec<String>,
    pub no_bootstrap: bool,
}

pub fn new_profile(ctx: &Ctx, args: NewArgs) -> Result<i32> {
    paths::validate_name(&args.name)?;
    let pdir = paths::profile_dir(&ctx.data, &args.name);
    if pdir.exists() {
        bail!(
            "profile {:?} already exists; clone it or pick another name",
            args.name
        );
    }
    let template = load_template_opt(ctx, args.template.as_deref())?;
    let cli_env = parse_env_pairs(&args.setenv)?;
    let mut eff = Effective::from_config_template(&ctx.cfg, template.as_ref()).with_cli(
        args.image.clone(),
        args.user.clone(),
        args.shell.clone(),
        args.persistence.clone(),
        args.binds.clone(),
        args.binds_ro.clone(),
        cli_env,
    )?;
    if eff.image.is_empty() {
        bail!(
            "no image for the new profile: pass --image or --template, or set default_image in the profilo config"
        );
    }
    let image_path = ctx.require_image(&eff.image)?;

    // Never plain-copy a rootfs: reflink persistence needs actual reflink.
    if eff.persistence == Persistence::Reflink && !fsutil::supports_reflink(&ctx.data) {
        if args
            .persistence
            .as_deref()
            .is_some_and(|p| p.eq_ignore_ascii_case("reflink"))
        {
            bail!(
                "--persistence reflink was requested, but {} does not support reflink; use overlay persistence or a reflink-capable filesystem (btrfs, XFS with reflink=1)",
                ctx.data.display()
            );
        }
        println!(
            "{} no reflink on {}; new profiles here use overlay persistence",
            fmt::yellow("note:"),
            ctx.data.display()
        );
        eff.persistence = Persistence::Overlay;
    }

    let home = paths::profile_home_dir(&ctx.data, &args.name);
    // Everything up to writing profile.toml is one creation step: if any of
    // it fails, no half-built profile is left behind.
    let created: Result<()> = (|| {
        std::fs::create_dir_all(&home)
            .with_context(|| format!("creating {}", home.display()))?;
        if let Some(tn) = &args.template {
            let t_home = paths::template_home(&ctx.data, tn);
            if t_home.is_dir() {
                fsutil::copy_tree(&t_home, &home)?;
            }
        }
        session::seed_shell_rc(&home)?;
        match eff.persistence {
            Persistence::Reflink => {
                println!(
                    "{} reflink-copying image {}",
                    fmt::dim("::"),
                    fmt::bold(&eff.image)
                );
                fsutil::copy_tree(&image_path, &paths::profile_root_dir(&ctx.data, &args.name))?;
            }
            Persistence::Overlay => {
                ensure_overlay_uppers(ctx, &args.name, &eff.overlay_dirs)?;
            }
        }
        let profile = Profile {
            template: args.template.clone(),
            image: eff.image.clone(),
            user: eff.user.clone(),
            shell: eff.shell.clone(),
            persistence: eff.persistence.as_str().to_string(),
            overlay_dirs: eff.overlay_dirs.clone(),
            binds: eff.binds.clone(),
            binds_ro: eff.binds_ro.clone(),
            env: eff.env.clone(),
            created: fmt::now_secs(),
            bootstrap_done: false,
            extra_nspawn_args: template
                .as_ref()
                .map(|t| t.extra_nspawn_args.clone())
                .unwrap_or_default(),
        };
        save_toml(&paths::profile_toml(&ctx.data, &args.name), &profile)
    })();
    if created.is_err() {
        let _ = fsutil::remove_tree(&pdir);
    }
    created?;

    println!(
        "{} created profile {} (image {}, mode {})",
        fmt::green("::"),
        fmt::bold(&args.name),
        eff.image,
        eff.persistence.as_str()
    );
    println!("{} home: {}", fmt::dim("::"), home.display());

    // Optional one-time bootstrap from the template.
    let bootstrap = template
        .as_ref()
        .and_then(|t| t.bootstrap.clone())
        .filter(|_| !args.no_bootstrap);
    if let Some(bs) = bootstrap {
        println!("{} bootstrap: {}", fmt::dim("::"), bs);
        let spec = bootstrap_spec(ctx, &args.name, &eff, &bs)?;
        let code = launch::spawn_wait(&spec, &ctx.launch)?;
        if code == 0 {
            let mut profile: Profile =
                load_toml(&paths::profile_toml(&ctx.data, &args.name))?;
            profile.bootstrap_done = true;
            save_toml(&paths::profile_toml(&ctx.data, &args.name), &profile)?;
            println!("{} bootstrap succeeded", fmt::green("::"));
        } else {
            println!(
                "{} bootstrap exited with status {code}; the profile is kept — rerun the command with `profilo run {} -- <cmd>`",
                fmt::yellow("note:"),
                args.name
            );
        }
    }
    Ok(0)
}

/// Launch spec for a bootstrap command: runs as container root, piped,
/// as PID 2, on the profile's persistent rootfs.
fn bootstrap_spec(ctx: &Ctx, name: &str, eff: &Effective, bootstrap: &str) -> Result<LaunchSpec> {
    let image_path = ctx.require_image(&eff.image)?;
    let rootfs = match eff.persistence {
        Persistence::Reflink => Rootfs::Directory(paths::profile_root_dir(&ctx.data, name)),
        Persistence::Overlay => Rootfs::Overlay {
            image: image_path,
            uppers: ensure_overlay_uppers(ctx, name, &eff.overlay_dirs)?,
        },
    };
    let container_home = if eff.user == "root" {
        "/root".to_string()
    } else {
        format!("/home/{}", eff.user)
    };
    let mut env = eff.env.clone();
    env.insert("PROFILO_PROFILE".into(), name.into());
    env.insert("PROFILO_IMAGE".into(), eff.image.clone());
    Ok(LaunchSpec {
        machine: paths::machine_name(&format!("bootstrap-{name}")),
        rootfs,
        home_bind: Some((paths::profile_home_dir(&ctx.data, name), container_home)),
        binds: eff.binds.clone(),
        binds_ro: eff.binds_ro.clone(),
        env,
        user: None,
        console: Console::Pipe,
        network: ctx.network(),
        boot: false,
        command: vec!["/bin/sh".into(), "-c".into(), bootstrap.to_string()],
        as_pid2: true,
        extra_args: eff.extra_nspawn_args.clone(),
        quiet: !ctx.launch.verbose,
    })
}

fn load_template_opt(ctx: &Ctx, name: Option<&str>) -> Result<Option<Template>> {
    match name {
        None => Ok(None),
        Some(tn) => {
            let tf = paths::template_file(&ctx.data, tn);
            if !tf.is_file() {
                bail!("no template named {tn:?}; create one with `profilo new-template {tn} [image]`");
            }
            Ok(Some(load_toml(&tf)?))
        }
    }
}

pub struct NewTemplateArgs {
    pub name: String,
    pub image: Option<String>,
    pub user: Option<String>,
    pub shell: Option<String>,
    pub persistence: Option<String>,
    pub overlay_dirs: Vec<String>,
    pub binds: Vec<String>,
    pub binds_ro: Vec<String>,
    pub setenv: Vec<String>,
    pub bootstrap: Option<String>,
}

pub fn new_template(ctx: &Ctx, a: NewTemplateArgs) -> Result<i32> {
    paths::validate_name(&a.name)?;
    let tf = paths::template_file(&ctx.data, &a.name);
    if tf.exists() {
        bail!("template {:?} already exists", a.name);
    }
    if let Some(p) = &a.persistence {
        Persistence::parse(p)?;
    }
    for d in &a.overlay_dirs {
        if !d.starts_with('/') {
            bail!("--overlay-dir {d:?} must be an absolute container path");
        }
    }
    let image = a
        .image
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ctx.cfg.default_image.clone());
    if image.is_empty() {
        bail!(
            "template needs an image: pass one as an argument, or set default_image in the profilo config"
        );
    }
    ctx.require_image(&image)?;

    let t = Template {
        image,
        user: a.user.clone().unwrap_or_default(),
        shell: a.shell.clone().unwrap_or_default(),
        persistence: a.persistence.clone().unwrap_or_default(),
        overlay_dirs: a.overlay_dirs.clone(),
        binds: a.binds.clone(),
        binds_ro: a.binds_ro.clone(),
        env: parse_env_pairs(&a.setenv)?,
        bootstrap: a.bootstrap.clone(),
        extra_nspawn_args: Vec::new(),
    };

    let home = paths::template_home(&ctx.data, &a.name);
    std::fs::create_dir_all(&home)
        .with_context(|| format!("creating {}", home.display()))?;
    session::seed_shell_rc(&home)?;
    save_toml(&tf, &t)?;

    println!(
        "{} created template {} (image {})",
        fmt::green("::"),
        fmt::bold(&a.name),
        t.image
    );
    println!(
        "{} seed home: {} (its contents are copied into new profiles)",
        fmt::dim("::"),
        home.display()
    );
    Ok(0)
}

pub fn rm_template(ctx: &Ctx, name: &str) -> Result<i32> {
    paths::validate_name(name)?;
    let tf = paths::template_file(&ctx.data, name);
    let home = paths::template_home(&ctx.data, name);
    if !tf.is_file() && !home.is_dir() {
        bail!("no template named {name:?}");
    }
    if home.is_dir() {
        fsutil::remove_tree(&home)?;
    }
    if tf.is_file() {
        std::fs::remove_file(&tf).with_context(|| format!("removing {}", tf.display()))?;
    }
    println!("{} removed template {name}", fmt::red("::"));
    Ok(0)
}
