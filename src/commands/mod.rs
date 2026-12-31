//! Command implementations and shared context.

pub mod image;
pub mod list;
pub mod misc;
pub mod new;
pub mod shell;

use crate::config::Config;
use crate::launch::{LaunchOpts, Network};
use crate::paths;
use anyhow::{bail, Result};
use std::path::PathBuf;

/// Resolved global state, shared by all commands.
pub struct Ctx {
    pub cfg: Config,
    pub data: PathBuf,
    pub runtime: PathBuf,
    pub launch: LaunchOpts,
}

impl Ctx {
    /// Path of an imported image, verified to exist.
    pub fn require_image(&self, name: &str) -> Result<PathBuf> {
        let p = paths::image_dir(&self.data, name);
        if !p.is_dir() {
            bail!(
                "image {name:?} not found (expected at {})
  import one with: profilo image import {name} <tarball-or-dir>",
                p.display()
            );
        }
        Ok(p)
    }

    /// Container networking for this invocation.
    ///
    /// Unprivileged nspawn only supports isolated networking (loopback or a
    /// veth link), so "auto" picks private/veth there and host networking in
    /// --root mode. "host" is likewise only honored with --root.
    pub fn network(&self) -> Network {
        match self.cfg.network.as_str() {
            "host" if self.launch.root => Network::Host,
            "veth" => Network::Veth,
            "private" => Network::Private,
            "host" => Network::Private,
            _ => {
                if self.launch.root {
                    Network::Host
                } else if networkd_active() {
                    Network::Veth
                } else {
                    Network::Private
                }
            }
        }
    }
}

fn networkd_active() -> bool {
    std::process::Command::new("systemctl")
        .args(["is-active", "systemd-networkd"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "active")
        .unwrap_or(false)
}
