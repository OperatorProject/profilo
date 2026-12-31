//! XDG-aware directory layout and name validation.
//!
//! ```text
//! $XDG_DATA_HOME/profilo/
//!   images/<name>/            rootfs trees
//!   templates/<name>.toml     template settings
//!   templates/<name>.home/    seed home for the template
//!   profiles/<name>/
//!     profile.toml
//!     root/                   persistence = "reflink": full rootfs copy
//!     overlays/<slug>/       persistence = "overlay": overlay upper dirs
//!     home/                   persistent home, bind-mounted into the container
//!     lock                    held while the container runs
//! $XDG_CONFIG_HOME/profilo/config.toml
//! $XDG_RUNTIME_DIR/profilo/sessions/<id>/   disposable sessions
//! ```

use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

/// Validate profile, template and image names so they can be used as
/// path components and (sanitized) machine names.
pub fn validate_name(name: &str) -> Result<()> {
    if name.is_empty() {
        bail!("name must not be empty");
    }
    if name.len() > 64 {
        bail!("name {name:?} is too long (max 64 characters)");
    }
    let mut it = name.chars();
    if !it.next().is_some_and(|c| c.is_ascii_alphanumeric()) {
        bail!("name {name:?} must start with an ASCII letter or digit");
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        bail!("name {name:?} may only contain ASCII letters, digits, '_', '-' and '.'");
    }
    if name == "." || name == ".." || name.ends_with('.') {
        bail!("name {name:?} is reserved or ambiguous");
    }
    Ok(())
}

fn home() -> Result<PathBuf> {
    match std::env::var_os("HOME").filter(|h| !h.is_empty()) {
        Some(h) => Ok(PathBuf::from(h)),
        _ => bail!("$HOME is not set; cannot locate the profilo directories"),
    }
}

/// Root of all profilo state (images, templates, profiles).
pub fn data_dir(override_dir: Option<&str>) -> Result<PathBuf> {
    if let Some(d) = override_dir.filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(d));
    }
    let base = match std::env::var_os("XDG_DATA_HOME").filter(|s| !s.is_empty()) {
        Some(x) => PathBuf::from(x),
        None => home()?.join(".local").join("share"),
    };
    Ok(base.join("profilo"))
}

pub fn config_dir() -> Result<PathBuf> {
    let base = match std::env::var_os("XDG_CONFIG_HOME").filter(|s| !s.is_empty()) {
        Some(x) => PathBuf::from(x),
        None => home()?.join(".config"),
    };
    Ok(base.join("profilo"))
}

pub fn config_file() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.toml"))
}

/// Where disposable session state lives. Prefers the per-user runtime
/// directory (tmpfs, gone at logout); falls back to /tmp/profilo-$UID.
pub fn runtime_dir(override_dir: Option<&str>) -> Result<PathBuf> {
    if let Some(d) = override_dir.filter(|s| !s.is_empty()) {
        return Ok(PathBuf::from(d));
    }
    match std::env::var_os("XDG_RUNTIME_DIR").filter(|s| !s.is_empty()) {
        Some(x) => Ok(PathBuf::from(x).join("profilo")),
        None => {
            let uid = unsafe { libc::getuid() };
            Ok(Path::new("/tmp").join(format!("profilo-{uid}")))
        }
    }
}

pub fn images_dir(data: &Path) -> PathBuf {
    data.join("images")
}

pub fn image_dir(data: &Path, name: &str) -> PathBuf {
    images_dir(data).join(name)
}

pub fn templates_dir(data: &Path) -> PathBuf {
    data.join("templates")
}

pub fn template_file(data: &Path, name: &str) -> PathBuf {
    templates_dir(data).join(format!("{name}.toml"))
}

/// Seed home directory that belongs to a template.
pub fn template_home(data: &Path, name: &str) -> PathBuf {
    templates_dir(data).join(format!("{name}.home"))
}

pub fn profiles_dir(data: &Path) -> PathBuf {
    data.join("profiles")
}

pub fn profile_dir(data: &Path, name: &str) -> PathBuf {
    profiles_dir(data).join(name)
}

pub fn profile_toml(data: &Path, name: &str) -> PathBuf {
    profile_dir(data, name).join("profile.toml")
}

pub fn profile_home_dir(data: &Path, name: &str) -> PathBuf {
    profile_dir(data, name).join("home")
}

pub fn profile_root_dir(data: &Path, name: &str) -> PathBuf {
    profile_dir(data, name).join("root")
}

pub fn profile_overlays_dir(data: &Path, name: &str) -> PathBuf {
    profile_dir(data, name).join("overlays")
}

pub fn profile_lock(data: &Path, name: &str) -> PathBuf {
    profile_dir(data, name).join("lock")
}

pub fn sessions_dir(runtime: &Path) -> PathBuf {
    runtime.join("sessions")
}

/// Sanitize a profile name into a valid nspawn machine (and hostname) name.
pub fn machine_name(profile: &str) -> String {
    let lower: String = profile
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = lower.trim_matches('-');
    let name = if trimmed.is_empty() {
        "machine".to_string()
    } else {
        trimmed.to_string()
    };
    let full = format!("profilo-{name}");
    full.chars().take(64).collect()
}

/// Turn a container path like "/usr/local" into a directory name usable for
/// the overlay upper dir.
pub fn overlay_slug(dir: &str) -> String {
    let trimmed = dir.trim_start_matches('/');
    let mut slug: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '-'
            }
        })
        .collect();
    let collapsed = slug.trim_matches('-').to_string();
    slug = if collapsed.is_empty() {
        "root".to_string()
    } else {
        collapsed
    };
    slug
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(validate_name("my-project").is_ok());
        assert!(validate_name("bobcorp").is_ok());
        assert!(validate_name("a1.b_c").is_ok());
        assert!(validate_name("").is_err());
        assert!(validate_name("-foo").is_err());
        assert!(validate_name("../etc").is_err());
        assert!(validate_name("a:b").is_err());
        assert!(validate_name(".hidden").is_err());
        assert!(validate_name("foo.").is_err());
    }

    #[test]
    fn machine_names() {
        assert_eq!(machine_name("my-project"), "profilo-my-project");
        assert_eq!(machine_name("Bob.Corp_2"), "profilo-bob-corp-2");
        assert_eq!(machine_name("---"), "profilo-machine");
        let long = "x".repeat(200);
        assert!(machine_name(&long).len() <= 64);
    }

    #[test]
    fn slugs() {
        assert_eq!(overlay_slug("/etc"), "etc");
        assert_eq!(overlay_slug("/usr/local"), "usr-local");
        assert_eq!(overlay_slug("/"), "root");
    }
}
