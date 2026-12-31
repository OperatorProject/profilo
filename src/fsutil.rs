//! Filesystem helpers: reflink-aware copies, disk usage, tar extraction.

use anyhow::{bail, Context, Result};
use std::fs;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Copy the contents of `src` into `dst` using `cp -a --reflink=auto`.
/// Reflink-capable filesystems (btrfs, XFS with reflink=1) make this a
/// cheap copy-on-write snapshot; other filesystems get a full copy.
pub fn copy_tree(src: &Path, dst: &Path) -> Result<()> {
    if !src.is_dir() {
        bail!("{} is not a directory", src.display());
    }
    fs::create_dir_all(dst)
        .with_context(|| format!("creating {}", dst.display()))?;
    let status = Command::new("cp")
        .arg("-a")
        .arg("--reflink=auto")
        .arg("--")
        .arg(src.join("."))
        .arg(dst)
        .status()
        .with_context(|| format!("running cp to populate {}", dst.display()))?;
    if !status.success() {
        bail!("cp -a --reflink=auto {}/. {} failed", src.display(), dst.display());
    }
    Ok(())
}

/// Recursively sum file sizes under `path`. Symlinks contribute nothing.
pub fn du(path: &Path) -> u64 {
    fn walk(dir: &Path, acc: &mut u64) {
        let rd = match fs::read_dir(dir) {
            Ok(rd) => rd,
            Err(_) => return,
        };
        for entry in rd.flatten() {
            let md = match entry.metadata() {
                Ok(md) => md,
                Err(_) => continue,
            };
            if md.is_dir() {
                walk(&entry.path(), acc);
            } else {
                *acc += md.len();
            }
        }
    }
    match fs::symlink_metadata(path) {
        Ok(md) if md.is_dir() => {
            let mut acc = 0;
            walk(path, &mut acc);
            acc
        }
        Ok(md) => md.len(),
        Err(_) => 0,
    }
}

const FICLONE: libc::c_ulong = 0x40049409;

/// Whether the filesystem containing `dir` supports reflink (FICLONE)
/// copies. Used to warn before expensive full copies.
pub fn supports_reflink(dir: &Path) -> bool {
    let a = dir.join(".profilo-reflink-probe-a");
    let b = dir.join(".profilo-reflink-probe-b");
    let _ = fs::remove_file(&a);
    let _ = fs::remove_file(&b);
    let (fa, fb) = match (fs::File::create(&a), fs::File::create(&b)) {
        (Ok(x), Ok(y)) => (x, y),
        _ => {
            let _ = fs::remove_file(&a);
            let _ = fs::remove_file(&b);
            return false;
        }
    };
    let ok = unsafe { libc::ioctl(fb.as_raw_fd(), FICLONE, fa.as_raw_fd()) == 0 };
    let _ = fs::remove_file(&a);
    let _ = fs::remove_file(&b);
    ok
}

/// Extract a tar archive into `dst`; compression is auto-detected by tar(1).
pub fn extract_tar(tar: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)
        .with_context(|| format!("creating {}", dst.display()))?;
    let status = Command::new("tar")
        .arg("-xf")
        .arg(tar)
        .arg("-C")
        .arg(dst)
        .status()
        .with_context(|| format!("running tar on {}", tar.display()))?;
    if !status.success() {
        bail!("tar -xf {} -C {} failed", tar.display(), dst.display());
    }
    Ok(())
}

/// Remove a file, symlink or directory tree if it exists.
/// Remove a file, symlink or directory tree if it exists. Rootfs trees
/// often contain directories without the owner-write bit (docker exports
/// ship a 0550 /root); grant it before deleting, or removal inside them
/// fails with EACCES.
pub fn remove_tree(path: &Path) -> Result<()> {
    fn grant_owner_write(dir: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let Ok(md) = fs::symlink_metadata(dir) else {
            return;
        };
        if !md.is_dir() {
            return;
        }
        let mode = md.permissions().mode();
        if mode & 0o200 == 0 {
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(mode | 0o200));
        }
        if let Ok(rd) = fs::read_dir(dir) {
            for entry in rd.flatten() {
                grant_owner_write(&entry.path());
            }
        }
    }
    grant_owner_write(path);
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e).with_context(|| format!("inspecting {}", path.display())),
        Ok(md) => {
            let res = if md.is_dir() {
                fs::remove_dir_all(path)
            } else {
                fs::remove_file(path)
            };
            res.with_context(|| format!("removing {}", path.display()))
        }
    }
}

/// Grant the owner read (and directories traverse) permission on entries
/// that lack it. Rootfs exports carry files without owner-read (a mode-0
/// /etc/shadow, 0111 sudo, ...); the extracted tree is owned by us, and both
/// later reflink copies and host-side tooling need to read these files.
/// Container semantics are unaffected: container root bypasses DAC anyway.
pub fn grant_owner_read(root: &Path) {
    fn walk(p: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let Ok(md) = fs::symlink_metadata(p) else {
            return;
        };
        if md.is_dir() {
            let mode = md.permissions().mode();
            if mode & 0o500 != 0o500 {
                let _ = fs::set_permissions(p, fs::Permissions::from_mode(mode | 0o500));
            }
            if let Ok(rd) = fs::read_dir(p) {
                for e in rd.flatten() {
                    walk(&e.path());
                }
            }
        } else if !md.file_type().is_symlink() {
            let mode = md.permissions().mode();
            if mode & 0o400 == 0 {
                let _ = fs::set_permissions(p, fs::Permissions::from_mode(mode | 0o400));
            }
        }
    }
    walk(root);
}

/// Random-ish identifier for session directories.
pub fn unique_id() -> String {
    let pid = std::process::id();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    format!("{pid:x}{nanos:08x}")
}

/// Set a path's mtime to a unix timestamp. Used by tests to age session dirs.
#[cfg(test)]
pub fn set_mtime(path: &Path, unix_secs: u64) -> Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let cstr = CString::new(path.as_os_str().as_bytes())
        .with_context(|| format!("path {} is not usable", path.display()))?;
    let ts = libc::timespec {
        tv_sec: unix_secs as libc::time_t,
        tv_nsec: 0,
    };
    let times = [ts, ts];
    let r = unsafe { libc::utimensat(libc::AT_FDCWD, cstr.as_ptr(), times.as_ptr(), 0) };
    if r != 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("setting mtime on {}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use std::path::PathBuf;

    /// Scratch directory for tests: $PROFILO_TEST_TMP when set, else the
    /// system temp dir.
    pub fn scratch(tag: &str) -> PathBuf {
        let base = std::env::var_os("PROFILO_TEST_TMP")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let d = base.join(format!("profilo-test-{tag}-{}", unique_id()));
        fs::create_dir_all(&d).expect("test scratch dir");
        d
    }
}

#[cfg(test)]
mod tests {
    use super::testing::scratch;
    use super::*;

    #[test]
    fn copy_tree_copies_contents_including_hidden() {
        let root = scratch("copy");
        let src = root.join("src");
        fs::create_dir_all(src.join("nested")).unwrap();
        fs::write(src.join("visible.txt"), "hi").unwrap();
        fs::write(src.join("nested/.dotfile"), "hidden").unwrap();
        let dst = root.join("dst");
        copy_tree(&src, &dst).unwrap();
        assert!(dst.join("visible.txt").is_file());
        assert_eq!(fs::read_to_string(dst.join("nested/.dotfile")).unwrap(), "hidden");
    }

    #[test]
    fn du_counts_nested_files() {
        let root = scratch("du");
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/f1"), "12345").unwrap();
        fs::write(root.join("a/b/f2"), "1234567890").unwrap();
        assert_eq!(du(&root), 15);
    }

    #[test]
    fn tar_roundtrip() {
        let root = scratch("tar");
        let tree = root.join("tree");
        fs::create_dir_all(tree.join("etc")).unwrap();
        fs::write(tree.join("etc/os-release"), "ID=test\n").unwrap();
        let tarball = root.join("tree.tar");
        let st = Command::new("tar")
            .arg("-cf")
            .arg(&tarball)
            .arg("-C")
            .arg(&tree)
            .arg(".")
            .status()
            .unwrap();
        assert!(st.success());
        let out = root.join("out");
        extract_tar(&tarball, &out).unwrap();
        assert_eq!(fs::read_to_string(out.join("etc/os-release")).unwrap(), "ID=test\n");
    }

    #[test]
    fn remove_tree_is_idempotent() {
        let root = scratch("rm");
        let p = root.join("x");
        fs::create_dir_all(p.join("deep")).unwrap();
        fs::write(p.join("deep/f"), "y").unwrap();
        remove_tree(&p).unwrap();
        assert!(!p.exists());
        remove_tree(&p).unwrap();
    }
}
