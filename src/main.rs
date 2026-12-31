//! profilo: dev environments and program profiles using systemd-nspawn.

mod catalog;
mod cli;
mod commands;
mod config;
mod doctor;
mod download;
mod fmt;
mod fsutil;
mod launch;
mod paths;
mod session;

use anyhow::Result;
use clap::Parser;
use cli::{Cli, Commands, ImageCmd};
use commands::{new, shell, Ctx};
use config::Config;
use launch::LaunchOpts;
use std::path::PathBuf;

fn main() {
    let cli = Cli::parse();
    fmt::init_color(cli.no_color);
    let code = match run(cli) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{} {e:#}", fmt::red("profilo:"));
            1
        }
    };
    std::process::exit(code);
}

fn run(cli: Cli) -> Result<i32> {
    let config_path: PathBuf = match &cli.config {
        Some(p) => p.clone(),
        None => paths::config_file()?,
    };
    let cfg = Config::load_or_create(&config_path)?;
    let data = paths::data_dir(cfg.data_dir.as_deref())?;
    let runtime = paths::runtime_dir(cfg.runtime_dir.as_deref())?;
    let launch_opts = LaunchOpts {
        root: cli.root,
        sudo_program: cfg.sudo_program.clone(),
        dry_run: cli.dry_run,
        verbose: cli.verbose,
    };
    let ctx = Ctx {
        cfg,
        data,
        runtime,
        launch: launch_opts,
    };

    // Opportunistic GC of stale disposable sessions.
    if !cli.dry_run {
        let _ = session::gc_sessions(&paths::sessions_dir(&ctx.runtime), ctx.cfg.session_gc_age);
    }

    match cli.command {
        Commands::New {
            name,
            template,
            image,
            bind,
            bind_ro,
            setenv,
            user,
            shell,
            persistence,
            no_bootstrap,
        } => new::new_profile(
            &ctx,
            new::NewArgs {
                name,
                template,
                image,
                user,
                shell,
                persistence,
                binds: bind,
                binds_ro: bind_ro,
                setenv,
                no_bootstrap,
            },
        ),
        Commands::NewTemplate {
            name,
            image,
            user,
            shell,
            persistence,
            overlay_dirs,
            bind,
            bind_ro,
            setenv,
            bootstrap,
        } => new::new_template(
            &ctx,
            new::NewTemplateArgs {
                name,
                image,
                user,
                shell,
                persistence,
                overlay_dirs,
                binds: bind,
                binds_ro: bind_ro,
                setenv,
                bootstrap,
            },
        ),
        Commands::RmTemplate { name } => new::rm_template(&ctx, &name),
        Commands::Shell {
            name,
            template,
            image,
            bind,
            bind_ro,
            setenv,
            ephemeral,
            boot,
        } => shell::shell(
            &ctx,
            shell::ShellArgs {
                name,
                template,
                image,
                binds: bind,
                binds_ro: bind_ro,
                setenv,
                ephemeral,
                boot,
                command: None,
            },
        ),
        Commands::Run {
            profile,
            template,
            image,
            bind,
            bind_ro,
            setenv,
            cmd,
        } => shell::shell(
            &ctx,
            shell::ShellArgs {
                name: profile,
                template,
                image,
                binds: bind,
                binds_ro: bind_ro,
                setenv,
                ephemeral: false,
                boot: false,
                command: Some(cmd),
            },
        ),
        Commands::List {
            templates,
            no_sizes,
        } => commands::list::list(&ctx, templates, no_sizes),
        Commands::Rm { names } => commands::misc::rm(&ctx, &names),
        Commands::Clone { src, dst } => commands::misc::clone(&ctx, &src, &dst),
        Commands::Home { name } => commands::misc::home(&ctx, &name),
        Commands::Gc { age } => commands::misc::gc(&ctx, age),
        Commands::Doctor => doctor::run(&ctx.data),
        Commands::Completions { shell: sh } => commands::misc::completions(sh),
        Commands::Image { cmd } => match cmd {
            ImageCmd::Import { name, path, force } => {
                commands::image::import(&ctx, &name, &path, force)
            }
            ImageCmd::List => commands::image::list(&ctx),
            ImageCmd::Pull {
                target,
                name,
                force,
                no_verify,
                sha256,
                insecure,
            } => commands::image::pull(
                &ctx,
                commands::image::PullArgs {
                    target,
                    name,
                    force,
                    no_verify,
                    sha256,
                    insecure,
                },
            ),
            ImageCmd::Catalog => commands::image::catalog(&ctx),
            ImageCmd::Rm { name, force } => commands::image::rm(&ctx, &name, force),
        },
    }
}
