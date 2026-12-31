//! Global config, templates and profile records, all TOML on disk.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const DEFAULT_OVERLAY_DIRS: &[&str] = &["/etc", "/var", "/usr"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Persistence {
    /// Each profile owns a full copy of the image (cheap via reflink).
    Reflink,
    /// Profiles share one read-only image; changes land in per-profile
    /// overlay upper dirs for the configured container paths.
    Overlay,
}

impl Persistence {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "reflink" => Ok(Persistence::Reflink),
            "overlay" => Ok(Persistence::Overlay),
            other => {
                bail!("unknown persistence mode {other:?}; expected \"reflink\" or \"overlay\"")
            }
        }
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Persistence::Reflink => "reflink",
            Persistence::Overlay => "overlay",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Image used when no template and no --image are given.
    pub default_image: String,
    pub default_shell: String,
    pub default_user: String,
    pub default_persistence: String,
    /// "auto" | "private" | "veth" | "host"
    pub network: String,
    /// Seconds after which an unlocked disposable session dir is collected.
    pub session_gc_age: u64,
    /// Container paths that get writable overlays in overlay mode.
    pub overlay_dirs: Vec<String>,
    pub nspawn_extra_args: Vec<String>,
    pub sudo_program: String,
    /// Program used to download rootfs archives (`image pull`).
    pub download_program: String,
    pub data_dir: Option<String>,
    pub runtime_dir: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            default_image: String::new(),
            default_shell: "bash".into(),
            default_user: "root".into(),
            default_persistence: "reflink".into(),
            network: "auto".into(),
            session_gc_age: 86_400,
            overlay_dirs: DEFAULT_OVERLAY_DIRS.iter().map(|s| s.to_string()).collect(),
            nspawn_extra_args: Vec::new(),
            sudo_program: "sudo".into(),
            download_program: "curl".into(),
            data_dir: None,
            runtime_dir: None,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        Persistence::parse(&self.default_persistence)?;
        match self.network.as_str() {
            "auto" | "private" | "veth" | "host" => {}
            other => bail!("unknown network mode {other:?}; expected auto, private, veth or host"),
        }
        Ok(())
    }

    /// Load from `path`, creating a commented default file if absent.
    pub fn load_or_create(path: &Path) -> Result<Config> {
        if !path.exists() {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("creating {}", parent.display()))?;
            }
            fs::write(path, default_config_toml())
                .with_context(|| format!("writing {}", path.display()))?;
            return Ok(Config::default());
        }
        let text =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let cfg: Config =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn persistence(&self) -> Persistence {
        Persistence::parse(&self.default_persistence).unwrap_or(Persistence::Reflink)
    }
}

/// The commented config written on first run. Keep parseable: a test checks
/// that this exact text parses into the default config.
pub fn default_config_toml() -> &'static str {
    r##"# profilo configuration; written on first run, safe to edit.
# Templates and profile.toml files override these defaults.

# Image for `profilo new`/`profilo shell` without a template or --image.
# Import one first: `profilo image import fedora ./rootfs.tar`
default_image = ""

# Shell and user inside new profiles.
default_shell = "bash"
default_user = "root"

# How profiles persist rootfs changes:
#   "reflink" - each profile gets its own copy of the image
#               (instant and cheap on btrfs/XFS, plain copy elsewhere)
#   "overlay" - profiles share one read-only image; changes are written to
#               per-profile overlay upper dirs for the paths in overlay_dirs
default_persistence = "reflink"

# Container networking:
#   "auto"    - loopback-only when rootless unless systemd-networkd is
#               running (then a veth link); host networking in --root mode
#   "private" - always loopback-only
#   "veth"    - always a virtual ethernet link (needs systemd-networkd)
#   "host"    - share the host network (only honored in --root mode)
network = "auto"

# Seconds after which an unlocked disposable session directory is collected
# by `profilo gc` (which also runs automatically). 86400 = one day.
session_gc_age = 86400

# Container paths that get writable per-profile overlay upper dirs when
# default_persistence = "overlay".
overlay_dirs = ["/etc", "/var", "/usr"]

# Extra arguments appended verbatim to every systemd-nspawn invocation.
nspawn_extra_args = []

# Privilege elevation program for --root mode.
sudo_program = "sudo"

# Program used by `profilo image pull` to download rootfs archives.
download_program = "curl"

# Optional overrides for where profilo keeps its state:
# data_dir = "/somewhere/profilo-data"
# runtime_dir = "/somewhere/profilo-runtime"
"##
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Template {
    pub image: String,
    /// Empty means: use the config default.
    pub user: String,
    pub shell: String,
    /// Empty means: use the config default.
    pub persistence: String,
    /// Empty means: use the config default.
    pub overlay_dirs: Vec<String>,
    /// Verbatim --bind= arguments: "host-path:container-path[:options]".
    pub binds: Vec<String>,
    /// Verbatim --bind-ro= arguments.
    pub binds_ro: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Command string run once inside a fresh profile on `profilo new`.
    pub bootstrap: Option<String>,
    pub extra_nspawn_args: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    pub template: Option<String>,
    pub image: String,
    pub user: String,
    pub shell: String,
    /// "reflink" or "overlay".
    pub persistence: String,
    pub overlay_dirs: Vec<String>,
    pub binds: Vec<String>,
    pub binds_ro: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Unix seconds.
    pub created: u64,
    pub bootstrap_done: bool,
    pub extra_nspawn_args: Vec<String>,
}

impl Profile {
    pub fn persistence(&self) -> Persistence {
        Persistence::parse(&self.persistence).unwrap_or(Persistence::Reflink)
    }
}

pub fn load_toml<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn save_toml<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let text = toml::to_string_pretty(value)
        .with_context(|| format!("serializing for {}", path.display()))?;
    fs::write(path, text).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// Effective launch settings after merging config, template and CLI flags.
/// Precedence: CLI flags > template/profile record > config defaults.
#[derive(Debug, Clone)]
pub struct Effective {
    pub image: String,
    pub user: String,
    pub shell: String,
    pub persistence: Persistence,
    pub overlay_dirs: Vec<String>,
    pub binds: Vec<String>,
    pub binds_ro: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub extra_nspawn_args: Vec<String>,
}

impl Effective {
    /// Merge a template (if any) over config defaults.
    pub fn from_config_template(cfg: &Config, template: Option<&Template>) -> Self {
        let t = template.cloned().unwrap_or_default();
        let persistence = if t.persistence.is_empty() {
            cfg.persistence()
        } else {
            Persistence::parse(&t.persistence).unwrap_or_else(|_| cfg.persistence())
        };
        Self {
            image: if t.image.is_empty() {
                cfg.default_image.clone()
            } else {
                t.image.clone()
            },
            user: if t.user.is_empty() {
                cfg.default_user.clone()
            } else {
                t.user.clone()
            },
            shell: if t.shell.is_empty() {
                cfg.default_shell.clone()
            } else {
                t.shell.clone()
            },
            persistence,
            overlay_dirs: if t.overlay_dirs.is_empty() {
                cfg.overlay_dirs.clone()
            } else {
                t.overlay_dirs.clone()
            },
            binds: t.binds.clone(),
            binds_ro: t.binds_ro.clone(),
            env: t.env.clone(),
            extra_nspawn_args: [cfg.nspawn_extra_args.clone(), t.extra_nspawn_args.clone()]
                .concat(),
        }
    }

    /// Overlay CLI flag values on top.
    pub fn with_cli(
        mut self,
        image: Option<String>,
        user: Option<String>,
        shell: Option<String>,
        persistence: Option<String>,
        binds: Vec<String>,
        binds_ro: Vec<String>,
        env: BTreeMap<String, String>,
    ) -> Result<Self> {
        if let Some(i) = image.filter(|s| !s.is_empty()) {
            self.image = i;
        }
        if let Some(u) = user.filter(|s| !s.is_empty()) {
            self.user = u;
        }
        if let Some(s) = shell.filter(|s| !s.is_empty()) {
            self.shell = s;
        }
        if let Some(p) = persistence.filter(|s| !s.is_empty()) {
            self.persistence = Persistence::parse(&p)?;
        }
        self.binds.extend(binds);
        self.binds_ro.extend(binds_ro);
        self.env.extend(env);
        Ok(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_toml_parses_to_defaults() {
        let cfg: Config = toml::from_str(default_config_toml()).unwrap();
        let d = Config::default();
        assert_eq!(cfg.default_shell, d.default_shell);
        assert_eq!(cfg.default_persistence, d.default_persistence);
        assert_eq!(cfg.network, d.network);
        assert_eq!(cfg.session_gc_age, d.session_gc_age);
        assert_eq!(cfg.overlay_dirs, d.overlay_dirs);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn config_rejects_unknown_persistence() {
        let cfg = Config {
            default_persistence: "magic".into(),
            ..Config::default()
        };
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn template_roundtrip_and_merge() {
        let toml_src = r#"
image = "fedora"
shell = "zsh"
binds = ["/work:/work"]
env = { PROFILO_CLIENT = "bobcorp" }
bootstrap = "dnf install -y zsh"
"#;
        let t: Template = toml::from_str(toml_src).unwrap();
        assert_eq!(t.image, "fedora");
        assert_eq!(
            t.env.get("PROFILO_CLIENT").map(String::as_str),
            Some("bobcorp")
        );

        let cfg = Config::default();
        let e = Effective::from_config_template(&cfg, Some(&t));
        assert_eq!(e.shell, "zsh");
        assert_eq!(e.persistence, Persistence::Reflink);
        assert_eq!(e.overlay_dirs, cfg.overlay_dirs);
        assert_eq!(e.binds, vec!["/work:/work".to_string()]);

        let e = e
            .with_cli(
                Some("alpine".into()),
                None,
                None,
                Some("overlay".into()),
                vec![],
                vec![],
                BTreeMap::new(),
            )
            .unwrap();
        assert_eq!(e.image, "alpine");
        assert_eq!(e.persistence, Persistence::Overlay);
    }

    #[test]
    fn profile_roundtrip() {
        let p = Profile {
            template: Some("bobcorp".into()),
            image: "fedora".into(),
            persistence: "overlay".into(),
            created: 1_767_139_200,
            ..Profile::default()
        };
        let text = toml::to_string_pretty(&p).unwrap();
        let q: Profile = toml::from_str(&text).unwrap();
        assert_eq!(q.template.as_deref(), Some("bobcorp"));
        assert_eq!(q.created, 1_767_139_200);
        assert_eq!(q.persistence(), Persistence::Overlay);
    }
}
