//! Assembly and execution of systemd-nspawn invocations.
//!
//! The argv builder is pure and covered by golden tests; the docs-backed
//! decisions live here:
//! - `--overlay=` combines host dir trees and mounts them at a path in the
//!   container; it cannot replace the root, so overlay profiles share a
//!   read-only image (`--read-only`) and get writable overlays per container
//!   path (`--overlay=+<path>:<upper>:<path>`).
//! - `--bind=<home>:/root:rootidmap` id-maps the home dir so container root
//!   and the host user agree on ownership.
//! - `--console=pipe` and `--as-pid2` for non-interactive `run`.
//! - `--register=no` because profiles do not run a service manager.
//! - `-x/--ephemeral` gives disposable shells a throwaway rootfs snapshot.

use crate::fmt;
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

/// How the container root filesystem is set up.
#[derive(Debug, Clone)]
pub enum Rootfs {
    /// A full per-profile rootfs directory.
    Directory(PathBuf),
    /// A read-only shared image plus per-profile writable overlay upper
    /// dirs for a set of container paths.
    Overlay {
        image: PathBuf,
        /// (container path, host upper dir)
        uppers: Vec<(String, PathBuf)>,
    },
    /// A throwaway snapshot of an image, removed when the container exits.
    Ephemeral(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Console {
    /// Let nspawn decide (interactive on a tty, read-only otherwise).
    Auto,
    /// `--console=pipe`: pass our stdio through, for pipelines and `run`.
    Pipe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// Share the host network stack (privileged mode default).
    Host,
    /// Loopback only.
    Private,
    /// Virtual ethernet link; needs systemd-networkd on the host.
    Veth,
}

#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub machine: String,
    pub rootfs: Rootfs,
    /// (host path, container path) for the idmapped home bind.
    pub home_bind: Option<(PathBuf, String)>,
    /// Verbatim `--bind=` argument strings.
    pub binds: Vec<String>,
    /// Verbatim `--bind-ro=` argument strings.
    pub binds_ro: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Container user; None or Some("root") means container root.
    pub user: Option<String>,
    pub console: Console,
    pub network: Network,
    /// Boot a full init system instead of running a command.
    pub boot: bool,
    /// Container argv; empty means nspawn's default shell.
    pub command: Vec<String>,
    /// Run the command as PID 2 with a stub init (recommended for
    /// non-shell commands).
    pub as_pid2: bool,
    pub extra_args: Vec<String>,
    pub quiet: bool,
}

impl LaunchSpec {
    /// Build the systemd-nspawn argument vector (without the program name).
    pub fn build_args(&self) -> Vec<String> {
        let mut a: Vec<String> = Vec::new();
        if self.quiet {
            a.push("--quiet".into());
        }
        a.push(format!("--machine={}", self.machine));
        // Profiles do not run a service manager; registration is noise.
        a.push("--register=no".into());
        if self.console == Console::Pipe {
            a.push("--console=pipe".into());
        }
        match self.network {
            Network::Host => {}
            Network::Private => a.push("--private-network".into()),
            Network::Veth => a.push("--network-veth".into()),
        }
        match &self.rootfs {
            Rootfs::Directory(p) => {
                a.push("-D".into());
                a.push(p.display().to_string());
            }
            Rootfs::Ephemeral(p) => {
                a.push("-D".into());
                a.push(p.display().to_string());
                a.push("-x".into());
            }
            Rootfs::Overlay { image, uppers } => {
                a.push("-D".into());
                a.push(image.display().to_string());
                a.push("--read-only".into());
                for (dir, upper) in uppers {
                    // Layers left to right: the image's own tree ("+"
                    // prefix = relative to image root) is the lower layer,
                    // our upper dir is the writable top layer, and the
                    // last path is the mount point inside the container.
                    a.push(format!(
                        "--overlay=+{dir}:{}:{dir}",
                        upper.display()
                    ));
                }
            }
        }
        if let Some((host, container)) = &self.home_bind {
            a.push(format!("--bind={}:{}:rootidmap", host.display(), container));
        }
        for b in &self.binds {
            a.push(format!("--bind={b}"));
        }
        for b in &self.binds_ro {
            a.push(format!("--bind-ro={b}"));
        }
        for (k, v) in &self.env {
            a.push(format!("--setenv={k}={v}"));
        }
        if let Some(u) = self.user.as_deref().filter(|u| *u != "root") {
            a.push(format!("--user={u}"));
        }
        a.extend(self.extra_args.iter().cloned());
        if self.boot {
            a.push("--boot".into());
        } else if !self.command.is_empty() {
            if self.as_pid2 {
                a.push("--as-pid2".into());
            }
            a.extend(self.command.iter().cloned());
        }
        a
    }
}

#[derive(Debug, Clone)]
pub struct LaunchOpts {
    /// Run nspawn via sudo for full (privileged) functionality.
    pub root: bool,
    pub sudo_program: String,
    /// Print the invocation instead of running it.
    pub dry_run: bool,
    /// Print the invocation before running it.
    pub verbose: bool,
}

impl Default for LaunchOpts {
    fn default() -> Self {
        Self {
            root: false,
            sudo_program: "sudo".into(),
            dry_run: false,
            verbose: false,
        }
    }
}

fn full_argv(spec: &LaunchSpec, opts: &LaunchOpts) -> Vec<String> {
    let mut argv: Vec<String> = Vec::new();
    if opts.root {
        argv.push(opts.sudo_program.clone());
    }
    argv.push("systemd-nspawn".into());
    argv.extend(spec.build_args());
    argv
}

/// Replace the current process with systemd-nspawn. Lock file descriptors
/// without FD_CLOEXEC survive this, tying their lifetime to the container.
pub fn launch(spec: &LaunchSpec, opts: &LaunchOpts) -> Result<()> {
    let argv = full_argv(spec, opts);
    if opts.verbose || opts.dry_run {
        eprintln!(
            "{}",
            fmt::dim(&format!("+ {}", fmt::quote_join(&argv)))
        );
    }
    if opts.dry_run {
        return Ok(());
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    let err = cmd.exec();
    Err(anyhow::Error::from(err))
        .context("executing systemd-nspawn (is it installed and in PATH?)")
}

/// Spawn nspawn, wait for it, and return the container's exit code.
/// Used for bootstrap commands and tests.
pub fn spawn_wait(spec: &LaunchSpec, opts: &LaunchOpts) -> Result<i32> {
    let argv = full_argv(spec, opts);
    if opts.verbose || opts.dry_run {
        eprintln!(
            "{}",
            fmt::dim(&format!("+ {}", fmt::quote_join(&argv)))
        );
    }
    if opts.dry_run {
        return Ok(0);
    }
    let status = Command::new(&argv[0])
        .args(&argv[1..])
        .status()
        .context("running systemd-nspawn (is it installed and in PATH?)")?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_spec() -> LaunchSpec {
        LaunchSpec {
            machine: "profilo-test".into(),
            rootfs: Rootfs::Directory(PathBuf::from("/data/profiles/t/root")),
            home_bind: None,
            binds: vec![],
            binds_ro: vec![],
            env: BTreeMap::new(),
            user: None,
            console: Console::Auto,
            network: Network::Private,
            boot: false,
            command: vec![],
            as_pid2: false,
            extra_args: vec![],
            quiet: true,
        }
    }

    #[test]
    fn reflink_shell() {
        let s = base_spec();
        assert_eq!(
            s.build_args(),
            vec![
                "--quiet",
                "--machine=profilo-test",
                "--register=no",
                "--private-network",
                "-D",
                "/data/profiles/t/root",
            ]
        );
    }

    #[test]
    fn overlay_shell_with_home_bind_and_env() {
        let mut s = base_spec();
        s.rootfs = Rootfs::Overlay {
            image: PathBuf::from("/data/images/fedora"),
            uppers: vec![
                ("/etc".into(), PathBuf::from("/data/profiles/t/overlays/etc")),
                ("/usr".into(), PathBuf::from("/data/profiles/t/overlays/usr")),
            ],
        };
        s.home_bind = Some((PathBuf::from("/data/profiles/t/home"), "/root".into()));
        s.binds = vec!["/work:/work".into()];
        s.env.insert("PROFILO_PROFILE".into(), "t".into());
        s.command = vec!["bash".into(), "-l".into()];
        assert_eq!(
            s.build_args(),
            vec![
                "--quiet",
                "--machine=profilo-test",
                "--register=no",
                "--private-network",
                "-D",
                "/data/images/fedora",
                "--read-only",
                "--overlay=+/etc:/data/profiles/t/overlays/etc:/etc",
                "--overlay=+/usr:/data/profiles/t/overlays/usr:/usr",
                "--bind=/data/profiles/t/home:/root:rootidmap",
                "--bind=/work:/work",
                "--setenv=PROFILO_PROFILE=t",
                "bash",
                "-l",
            ]
        );
    }

    #[test]
    fn disposable_and_run() {
        let mut s = base_spec();
        s.rootfs = Rootfs::Ephemeral(PathBuf::from("/data/images/fedora"));
        s.home_bind = Some((PathBuf::from("/run/user/1000/profilo/sessions/s1/home"), "/root".into()));
        s.console = Console::Pipe;
        s.command = vec!["cargo".into(), "test".into()];
        s.as_pid2 = true;
        s.network = Network::Veth;
        assert_eq!(
            s.build_args(),
            vec![
                "--quiet",
                "--machine=profilo-test",
                "--register=no",
                "--console=pipe",
                "--network-veth",
                "-D",
                "/data/images/fedora",
                "-x",
                "--bind=/run/user/1000/profilo/sessions/s1/home:/root:rootidmap",
                "--as-pid2",
                "cargo",
                "test",
            ]
        );
    }

    #[test]
    fn root_user_boot_and_host_network() {
        let mut s = base_spec();
        s.network = Network::Host;
        s.user = Some("dev".into());
        s.boot = true;
        s.quiet = false;
        s.binds_ro = vec!["/etc/passwd".into()];
        s.extra_args = vec!["--capability=all".into()];
        assert_eq!(
            s.build_args(),
            vec![
                "--machine=profilo-test",
                "--register=no",
                "-D",
                "/data/profiles/t/root",
                "--bind-ro=/etc/passwd",
                "--user=dev",
                "--capability=all",
                "--boot",
            ]
        );
    }
}
