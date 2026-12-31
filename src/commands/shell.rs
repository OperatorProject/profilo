//! `shell` (and its `enter` alias), `run`, and their disposable variants.
//!
//! Named profiles are persistent and locked while running. Disposable shells
//! get a session directory under `$XDG_RUNTIME_DIR`, a seeded home and a
//! throwaway rootfs snapshot (`-x`).

use super::Ctx;
use crate::config::{Config, Effective, Persistence, Profile, Template};
use crate::fmt;
use crate::fsutil;
use crate::launch::{launch, Console, LaunchSpec, Network, Rootfs};
use crate::paths;
use crate::session::{self, Lock, Session};
use anyhow::{bail, Context as _, Result};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub struct ShellArgs {
    pub name: Option<String>,
    pub template: Option<String>,
    pub image: Option<String>,
    pub binds: Vec<String>,
    pub binds_ro: Vec<String>,
    pub setenv: Vec<String>,
    /// Run a named profile's rootfs ephemerally; the persistent home stays.
    pub ephemeral: bool,
    /// Boot the image's init system instead of running a shell or command.
    pub boot: bool,
    /// Command to run instead of a shell; `Some` means `run` semantics
    /// (console=pipe, --as-pid2, exit code forwarded).
    pub command: Option<Vec<String>>,
}

/// Everything the launch step needs, resolved from the target kind.
struct Resolved {
    eff: Effective,
    home: PathBuf,
    lock: PathBuf,
    machine_tag: String,
    profile_name: Option<String>,
    template_name: Option<String>,
    session_id: Option<String>,
    rootfs: Rootfs,
}

pub fn shell(ctx: &Ctx, args: ShellArgs) -> Result<i32> {
    if let Some(cmd) = &args.command {
        if cmd.is_empty() {
            bail!("nothing to run; use `profilo shell` for an interactive shell");
        }
        if args.boot {
            bail!("--boot cannot be combined with a command");
        }
    }
    if args.name.is_some() && args.template.is_some() {
        bail!("pass either a profile name or --template, not both");
    }
    let cli_env = parse_env_pairs(&args.setenv)?;
    let network = ctx.network();

    let t: Resolved = if let Some(name) = args.name.clone() {
        resolve_profile(ctx, &name, &args, cli_env)?
    } else {
        resolve_disposable(ctx, &args, cli_env)?
    };

    // Container path the persistent home is mounted at.
    let container_home = if t.eff.user == "root" {
        "/root".to_string()
    } else {
        format!("/home/{}", t.eff.user)
    };

    let mut env = t.eff.env.clone();
    if let Some(term) = std::env::var_os("TERM").filter(|v| !v.is_empty()) {
        env.insert("TERM".into(), term.to_string_lossy().into_owned());
    }
    env.insert("PROFILO_IMAGE".into(), t.eff.image.clone());
    if let Some(n) = &t.profile_name {
        env.insert("PROFILO_PROFILE".into(), n.clone());
    }
    if let Some(id) = &t.session_id {
        env.insert("PROFILO_SESSION".into(), id.clone());
    }
    if let Some(tn) = &t.template_name {
        env.insert("PROFILO_TEMPLATE".into(), tn.clone());
    }

    let command = if let Some(cmd) = &args.command {
        cmd.clone()
    } else if t.eff.shell.is_empty() {
        Vec::new() // let nspawn launch its default shell
    } else {
        vec![t.eff.shell.clone(), "-l".into()]
    };

    let spec = LaunchSpec {
        machine: paths::machine_name(&t.machine_tag),
        rootfs: t.rootfs.clone(),
        home_bind: Some((t.home.clone(), container_home)),
        binds: t.eff.binds.clone(),
        binds_ro: t.eff.binds_ro.clone(),
        env,
        user: if t.eff.user == "root" {
            None
        } else {
            Some(t.eff.user.clone())
        },
        console: if args.command.is_some() {
            Console::Pipe
        } else {
            Console::Auto
        },
        network,
        boot: args.boot,
        command,
        as_pid2: args.command.is_some(),
        extra_args: t.eff.extra_nspawn_args.clone(),
        quiet: !ctx.launch.verbose,
    };

    let kind = match (&t.profile_name, &t.session_id) {
        (Some(n), _) => format!("profile {n}"),
        (None, Some(id)) => format!("disposable {id}"),
        (None, None) => "disposable".to_string(),
    };
    let mode = match &t.rootfs {
        Rootfs::Directory(_) => "reflink",
        Rootfs::Overlay { .. } => "overlay",
        Rootfs::Ephemeral(_) => "ephemeral",
    };
    eprintln!(
        "{} {} {}",
        fmt::dim("[profilo]"),
        fmt::bold(&kind),
        fmt::dim(&format!(
            "(image {}, mode {}, net {})",
            t.eff.image,
            mode,
            match network {
                Network::Host => "host",
                Network::Private => "private",
                Network::Veth => "veth",
            }
        ))
    );

    // Hold the lock across exec so it lives exactly as long as the container.
    if !ctx.launch.dry_run {
        match Lock::try_acquire(&t.lock)? {
            Some(l) => l.hand_to_container(),
            None => bail!(
                "{kind} is already running (its lock is held); close the other profilo shell first"
            ),
        }
    }

    launch(&spec, &ctx.launch)?;
    Ok(0)
}

fn resolve_profile(ctx: &Ctx, name: &str, args: &ShellArgs, cli_env: BTreeMap<String, String>) -> Result<Resolved> {
    paths::validate_name(name)?;
    let toml_path = paths::profile_toml(&ctx.data, name);
    if !toml_path.is_file() {
        bail!("no profile named {name:?}; create one with `profilo new {name}`");
    }
    let profile: Profile = crate::config::load_toml(&toml_path)
        .with_context(|| format!("profile {name:?} is unreadable; remove and recreate it"))?;
    let eff = effective_from_profile(&ctx.cfg, &profile).with_cli(
        args.image.clone(),
        None,
        None,
        None,
        args.binds.clone(),
        args.binds_ro.clone(),
        cli_env,
    )?;
    let image_path = ctx.require_image(&eff.image)?;
    let rootfs = if args.ephemeral {
        Rootfs::Ephemeral(image_path)
    } else {
        match eff.persistence {
            Persistence::Reflink => Rootfs::Directory(paths::profile_root_dir(&ctx.data, name)),
            Persistence::Overlay => {
                let uppers = ensure_overlay_uppers(ctx, name, &eff.overlay_dirs)?;
                Rootfs::Overlay {
                    image: image_path,
                    uppers,
                }
            }
        }
    };
    Ok(Resolved {
        eff,
        home: paths::profile_home_dir(&ctx.data, name),
        lock: paths::profile_lock(&ctx.data, name),
        machine_tag: name.to_string(),
        profile_name: Some(name.to_string()),
        template_name: profile.template.clone(),
        session_id: None,
        rootfs,
    })
}

fn resolve_disposable(
    ctx: &Ctx,
    args: &ShellArgs,
    cli_env: BTreeMap<String, String>,
) -> Result<Resolved> {
    let template = match &args.template {
        Some(tn) => {
            let tf = paths::template_file(&ctx.data, tn);
            if !tf.is_file() {
                bail!("no template named {tn:?}; create one with `profilo new-template {tn} [image]`");
            }
            let t: Template = crate::config::load_toml(&tf)?;
            Some(t)
        }
        None => None,
    };
    let eff = Effective::from_config_template(&ctx.cfg, template.as_ref()).with_cli(
        args.image.clone(),
        None,
        None,
        None,
        args.binds.clone(),
        args.binds_ro.clone(),
        cli_env,
    )?;
    if eff.image.is_empty() {
        bail!(
            "no image for a disposable shell: pass --image or --template, or set default_image in the profilo config"
        );
    }
    let image_path = ctx.require_image(&eff.image)?;

    let sessions = paths::sessions_dir(&ctx.runtime);
    let tag = args
        .template
        .clone()
        .unwrap_or_else(|| eff.image.clone());
    let session: Session = session::create_session(&sessions, &tag)?;
    if let Some(tn) = &args.template {
        let t_home = paths::template_home(&ctx.data, tn);
        if t_home.is_dir() {
            fsutil::copy_tree(&t_home, &session.home)?;
        }
    }
    session::seed_shell_rc(&session.home)?;

    Ok(Resolved {
        eff,
        home: session.home.clone(),
        lock: session.dir.join("lock"),
        machine_tag: session.id.clone(),
        profile_name: None,
        template_name: args.template.clone(),
        session_id: Some(session.id),
        rootfs: Rootfs::Ephemeral(image_path),
    })
}

/// Create any missing overlay upper dirs for a profile and return the
/// (container path, host upper dir) pairs.
pub(crate) fn ensure_overlay_uppers(
    ctx: &Ctx,
    name: &str,
    overlay_dirs: &[String],
) -> Result<Vec<(String, PathBuf)>> {
    let base = paths::profile_overlays_dir(&ctx.data, name);
    let mut uppers = Vec::new();
    for dir in overlay_dirs {
        if !dir.starts_with('/') {
            bail!("overlay dir {dir:?} must be an absolute container path");
        }
        let upper = base.join(paths::overlay_slug(dir));
        std::fs::create_dir_all(&upper)
            .with_context(|| format!("creating {}", upper.display()))?;
        uppers.push((dir.clone(), upper));
    }
    Ok(uppers)
}

pub(crate) fn effective_from_profile(cfg: &Config, p: &Profile) -> Effective {
    Effective {
        image: p.image.clone(),
        user: if p.user.is_empty() {
            cfg.default_user.clone()
        } else {
            p.user.clone()
        },
        shell: if p.shell.is_empty() {
            cfg.default_shell.clone()
        } else {
            p.shell.clone()
        },
        persistence: p.persistence(),
        overlay_dirs: if p.overlay_dirs.is_empty() {
            cfg.overlay_dirs.clone()
        } else {
            p.overlay_dirs.clone()
        },
        binds: p.binds.clone(),
        binds_ro: p.binds_ro.clone(),
        env: p.env.clone(),
        extra_nspawn_args: [cfg.nspawn_extra_args.clone(), p.extra_nspawn_args.clone()].concat(),
    }
}

pub(crate) fn parse_env_pairs(items: &[String]) -> Result<BTreeMap<String, String>> {
    let mut m = BTreeMap::new();
    for it in items {
        let (k, v) = it
            .split_once('=')
            .with_context(|| format!("--setenv expects NAME=VALUE, got {it:?}"))?;
        if k.is_empty() {
            bail!("--setenv expects NAME=VALUE, got {it:?}");
        }
        m.insert(k.to_string(), v.to_string());
    }
    Ok(m)
}
