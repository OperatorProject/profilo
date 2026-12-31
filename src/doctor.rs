//! `profilo doctor`: checks whether this machine can run profilo rootless
//! and privileged, with reflink or overlay persistence.

use crate::fmt;
use anyhow::Result;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    Warn,
    Fail,
    Info,
}

pub struct Check {
    pub status: Status,
    pub text: String,
    pub hint: Option<String>,
}

fn ok(text: impl Into<String>) -> Check {
    Check {
        status: Status::Ok,
        text: text.into(),
        hint: None,
    }
}
fn warn(text: impl Into<String>) -> Check {
    Check {
        status: Status::Warn,
        text: text.into(),
        hint: None,
    }
}
fn fail(text: impl Into<String>, hint: impl Into<String>) -> Check {
    Check {
        status: Status::Fail,
        text: text.into(),
        hint: Some(hint.into()),
    }
}
fn info(text: impl Into<String>) -> Check {
    Check {
        status: Status::Info,
        text: text.into(),
        hint: None,
    }
}

fn cmd_output(program: &str, args: &[&str]) -> Option<String> {
    Command::new(program)
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn cmd_success(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn nspawn_version() -> Option<u32> {
    cmd_output("systemd-nspawn", &["--version"])
        .and_then(|out| out.lines().next()?.split_whitespace().nth(1)?.parse().ok())
}

fn current_username() -> Option<String> {
    let uid = unsafe { libc::getuid() };
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    for line in passwd.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() >= 3 && fields[2].parse::<u32>().ok() == Some(uid) {
            return Some(fields[0].to_string());
        }
    }
    None
}

fn has_subid_range(file: &str, user: &str) -> bool {
    std::fs::read_to_string(file)
        .map(|t| {
            t.lines()
                .filter(|l| !l.trim_start().starts_with('#'))
                .any(|l| l.split(':').next() == Some(user))
        })
        .unwrap_or(false)
}

fn systemctl_active(unit: &str) -> Option<bool> {
    cmd_output("systemctl", &["is-active", unit]).map(|s| s == "active")
}

/// Probe an unprivileged overlayfs mount in a scratch directory, the way
/// rootless profiles will use it.
fn probe_unpriv_overlay(data: &Path) -> Option<bool> {
    let root = data.join(format!(".doctor-probe-{}", crate::fsutil::unique_id()));
    let lower = root.join("lower");
    let upper = root.join("upper");
    let work = root.join("work");
    let mnt = root.join("mnt");
    for d in [&lower, &upper, &work, &mnt] {
        std::fs::create_dir_all(d).ok()?;
    }
    std::fs::write(lower.join("f"), "probe").ok()?;
    let opts = format!(
        "lowerdir={},upperdir={},workdir={}",
        lower.display(),
        upper.display(),
        work.display()
    );
    let status = Command::new("unshare")
        .arg("-Ur")
        .arg("mount")
        .arg("-t")
        .arg("overlay")
        .arg("overlay")
        .arg(format!("-o{opts}"))
        .arg(&mnt)
        .status();
    let _ = crate::fsutil::remove_tree(&root);
    Some(status.map(|s| s.success()).unwrap_or(false))
}

pub fn run(data: &Path) -> Result<i32> {
    let mut checks: Vec<Check> = Vec::new();

    // --- systemd-nspawn itself ---
    match nspawn_version() {
        Some(v) if v >= 254 => checks.push(ok(format!(
            "systemd-nspawn {v} present (unprivileged managed mode supported)"
        ))),
        Some(v) => checks.push(warn(format!(
            "systemd-nspawn {v} predates unprivileged managed mode; rootless profiles may not work"
        ))),
        None => checks.push(fail(
            "systemd-nspawn not found in PATH",
            "install the systemd-container package",
        )),
    }

    // --- user namespaces ---
    let userns_ok = cmd_success("unshare", &["-Ur", "/bin/true"]);
    if userns_ok {
        checks.push(ok("kernel user namespaces work (unshare -Ur)"));
    } else {
        checks.push(fail(
            "unprivileged user namespaces do not work (unshare -Ur failed)",
            "check /proc/sys/user/max_user_namespaces and your distribution's userns policy",
        ));
    }
    let max_ns = std::fs::read_to_string("/proc/sys/user/max_user_namespaces")
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    checks.push(if max_ns > 0 {
        info(format!("max_user_namespaces = {max_ns}"))
    } else {
        warn("max_user_namespaces is zero: no user namespaces can be created")
    });

    // --- subordinate ranges ---
    if let Some(user) = current_username() {
        let has = has_subid_range("/etc/subuid", &user) && has_subid_range("/etc/subgid", &user);
        checks.push(if has {
            info(format!("subordinate UID/GID ranges configured for {user}"))
        } else {
            warn(format!(
                "no subordinate UID/GID ranges for {user}; nsresourced will use its dynamic pool"
            ))
        });
    }

    // --- nsresourced / mountfsd ---
    match systemctl_active("systemd-nsresourced.socket") {
        Some(true) => checks.push(ok("systemd-nsresourced socket is active")),
        Some(false) => checks.push(fail(
            "systemd-nsresourced socket is inactive: rootless containers cannot allocate user namespaces",
            "sudo systemctl enable --now systemd-nsresourced.socket",
        )),
        None => checks.push(warn("systemctl unavailable; cannot check systemd-nsresourced")),
    }
    match systemctl_active("systemd-mountfsd.socket") {
        Some(true) => checks.push(ok("systemd-mountfsd socket is active")),
        Some(false) => checks.push(fail(
            "systemd-mountfsd socket is inactive: rootless containers cannot mount",
            "sudo systemctl enable --now systemd-mountfsd.socket",
        )),
        None => checks.push(warn("systemctl unavailable; cannot check systemd-mountfsd")),
    }
    let varlink_ok = Command::new("timeout")
        .arg("5")
        .arg("varlinkctl")
        .arg("info")
        .arg("/run/systemd/io.systemd.NamespaceResource")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    checks.push(if varlink_ok {
        ok("nsresourced responds on io.systemd.NamespaceResource")
    } else {
        warn("nsresourced did not respond to a varlink probe within 5s")
    });

    // --- networking ---
    match systemctl_active("systemd-networkd") {
        Some(true) => checks.push(info(
            "systemd-networkd is active: rootless containers can get a veth link",
        )),
        Some(false) => checks.push(info(
            "systemd-networkd is inactive: rootless containers get loopback-only networking",
        )),
        None => {}
    }

    // --- filesystem capabilities ---
    let data_ok = std::fs::create_dir_all(data).is_ok();
    if !data_ok {
        checks.push(fail(
            format!("cannot create data directory {}", data.display()),
            "check permissions on your XDG_DATA_HOME",
        ));
    } else if crate::fsutil::supports_reflink(data) {
        checks.push(ok("reflink (FICLONE) works: profile copies are cheap"));
    } else {
        checks.push(warn(
            "no reflink on this filesystem: new profiles fall back to overlay persistence; explicit --persistence reflink will fail",
        ));
    }
    if userns_ok && data_ok {
        match probe_unpriv_overlay(data) {
            Some(true) => checks.push(ok(
                "unprivileged overlayfs mounts work (persistence = \"overlay\" ready)",
            )),
            Some(false) => checks.push(warn(
                "unprivileged overlayfs mount failed: use persistence = \"reflink\" or --root",
            )),
            None => checks.push(warn("could not probe unprivileged overlayfs mounts")),
        }
    }

    // --- rootless container smoke test ---
    // The definitive check: the quick probes above can all pass while user
    // namespace allocation still wedges in nsresourced.
    if userns_ok && !checks.iter().any(|c| c.status == Status::Fail) {
        checks.push(probe_rootless_container(data));
    }

    // --- misc ---
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(_) => checks.push(ok(
            "$XDG_RUNTIME_DIR is set (disposable sessions live on tmpfs)",
        )),
        None => checks.push(warn(
            "$XDG_RUNTIME_DIR is not set; disposable sessions fall back to /tmp/profilo-$UID",
        )),
    }
    if let Some(sel) = cmd_output("getenforce", &[]) {
        checks.push(info(format!(
            "SELinux: {sel} (rootless containers inherit your context)"
        )));
    }
    if cmd_success("sudo", &["-n", "true"]) {
        checks.push(ok("passwordless sudo available (--root mode ready)"));
    } else {
        checks.push(info("sudo needs a password (--root mode will prompt)"));
    }
    if cmd_success("curl", &["--version"]) {
        checks.push(ok(
            "curl present (`profilo image pull` can download rootfs archives)",
        ));
    } else {
        checks.push(warn(
            "curl not found: `profilo image pull` cannot download images (set download_program in config.toml, or import tarballs instead)"));
    }
    if cmd_success("sha256sum", &["--version"]) {
        checks.push(ok(
            "sha256sum present (pull downloads are checksum-verified)",
        ));
    } else {
        checks.push(warn(
            "sha256sum not found: `profilo image pull` cannot verify downloads (install coreutils, or pass --no-verify)"));
    }
    if let Some(k) = cmd_output("uname", &["-r"]) {
        checks.push(info(format!("kernel {k}")));
    }

    // --- report ---
    println!("{}", fmt::bold("profilo doctor"));
    println!();
    let mut any_fail = false;
    for c in &checks {
        let tag = match c.status {
            Status::Ok => fmt::green("  ok  "),
            Status::Warn => fmt::yellow(" warn "),
            Status::Fail => fmt::red(" FAIL "),
            Status::Info => fmt::dim(" info "),
        };
        println!("{tag} {}", c.text);
        if let Some(h) = &c.hint {
            println!("{}    {}", fmt::dim(""), fmt::dim(&format!("hint: {h}")));
        }
        if c.status == Status::Fail {
            any_fail = true;
        }
    }
    println!();
    let rootless_ready = checks.iter().all(|c| c.status != Status::Fail);
    if rootless_ready {
        println!("{}", fmt::green("rootless mode: ready"));
    } else {
        println!(
            "{}",
            fmt::yellow(
                "rootless mode: NOT ready (fix the FAIL lines above; use --root in the meantime)"
            )
        );
    }
    Ok(if any_fail { 1 } else { 0 })
}

/// Run a real rootless container against the first imported image.
/// Healthy systems finish in about a second; a wedged nsresourced shows up
/// as the timeout killing nspawn with no useful output.
fn probe_rootless_container(data: &Path) -> Check {
    let images = crate::paths::images_dir(data);
    let first = std::fs::read_dir(&images)
        .ok()
        .and_then(|rd| rd.flatten().find(|e| e.path().is_dir()).map(|e| e.path()));
    let Some(image) = first else {
        return info("no imported image; skipping the rootless container smoke test");
    };
    let out = Command::new("timeout")
        .arg("20")
        .arg("systemd-nspawn")
        .arg("-D")
        .arg(&image)
        .arg("--console=pipe")
        .arg("--register=no")
        .arg("--private-network")
        .arg("/bin/true")
        .output();
    match out {
        Ok(o) if o.status.success() => ok("rootless container smoke test passed"),
        Ok(o) => {
            let code = o.status.code().unwrap_or(-1);
            let text = String::from_utf8_lossy(&o.stderr);
            if code == 124 || text.contains("Failed to allocate user namespace") {
                fail(
                    "rootless container start hangs in nsresourced user namespace allocation",
                    "systemd/nsresourced defect on this system; use --root (sudo) and consider updating systemd",
                )
            } else if let Some(line) = text.lines().find(|l| !l.trim().is_empty()) {
                warn(format!("rootless container smoke test failed: {line}"))
            } else {
                warn("rootless container smoke test failed")
            }
        }
        Err(_) => warn("could not run the rootless container smoke test"),
    }
}
