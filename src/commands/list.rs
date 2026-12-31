//! `list`: profiles (default) or templates.

use super::Ctx;
use crate::config::{load_toml, Profile, Template};
use crate::fmt;
use crate::fsutil;
use crate::paths;
use crate::session::Lock;
use anyhow::Result;

pub fn list(ctx: &Ctx, templates: bool, no_sizes: bool) -> Result<i32> {
    if templates {
        list_templates(ctx, no_sizes)
    } else {
        list_profiles(ctx, no_sizes)
    }
}

fn list_profiles(ctx: &Ctx, no_sizes: bool) -> Result<i32> {
    let dir = paths::profiles_dir(&ctx.data);
    let mut entries: Vec<(String, Profile)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let name = match entry.file_name().into_string() {
                Ok(n) => n,
                Err(_) => continue,
            };
            let toml_path = entry.path().join("profile.toml");
            if !toml_path.is_file() {
                continue;
            }
            match load_toml::<Profile>(&toml_path) {
                Ok(p) => entries.push((name, p)),
                Err(e) => eprintln!(
                    "{} profile {name} is unreadable: {e:#}",
                    fmt::yellow("warn:")
                ),
            }
        }
    }
    if entries.is_empty() {
        println!("no profiles yet; create one with `profilo new <name> [-t <template>]`");
        return Ok(0);
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    println!("{}", fmt::bold("profiles:"));
    for (name, p) in &entries {
        let running = Lock::try_acquire(&paths::profile_lock(&ctx.data, name))
            .map(|l| l.is_none())
            .unwrap_or(false);
        let state = if running {
            fmt::green("running")
        } else {
            fmt::dim("stopped")
        };
        let image = if p.template.as_deref().is_some_and(|t| !t.is_empty()) {
            format!("{} ({})", p.image, p.template.clone().unwrap_or_default())
        } else {
            p.image.clone()
        };
        let size = if no_sizes {
            String::new()
        } else {
            let dir = paths::profile_dir(&ctx.data, name);
            let bytes = match p.persistence.as_str() {
                "overlay" => fsutil::du(&dir.join("overlays")) + fsutil::du(&dir.join("home")),
                _ => fsutil::du(&dir.join("root")) + fsutil::du(&dir.join("home")),
            };
            format!(" {:>9}", fmt::dim(&fmt::human_bytes(bytes)))
        };
        println!(
            "  {} {:<12} {} image={} created={}{}",
            fmt::bold(name),
            state,
            fmt::cyan(&format!("[{}]", p.persistence)),
            image,
            fmt::format_date(p.created),
            size
        );
    }
    Ok(0)
}

fn list_templates(ctx: &Ctx, no_sizes: bool) -> Result<i32> {
    let dir = paths::templates_dir(&ctx.data);
    let mut entries: Vec<(String, Template)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for entry in rd.flatten() {
            let fname = entry.file_name().to_string_lossy().into_owned();
            let Some(name) = fname.strip_suffix(".toml") else {
                continue;
            };
            if let Ok(t) = load_toml::<Template>(&entry.path()) {
                entries.push((name.to_string(), t));
            }
        }
    }
    if entries.is_empty() {
        println!("no templates yet; create one with `profilo new-template <name> [image]`");
        return Ok(0);
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    println!("{}", fmt::bold("templates:"));
    for (name, t) in &entries {
        let bootstrap = if t.bootstrap.as_deref().is_some_and(|b| !b.is_empty()) {
            fmt::dim(" (bootstrap)")
        } else {
            String::new()
        };
        let home = paths::template_home(&ctx.data, name);
        let home_size = if no_sizes || !home.is_dir() {
            String::new()
        } else {
            format!(" home={}", fmt::dim(&fmt::human_bytes(fsutil::du(&home))))
        };
        println!(
            "  {} image={}{}{}",
            fmt::bold(name),
            t.image,
            bootstrap,
            home_size
        );
    }
    Ok(0)
}
