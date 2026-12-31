//! Advisory locks, disposable session directories and their garbage
//! collection, plus the small shell startup files profilo seeds into fresh
//! homes.

use crate::fsutil;
use anyhow::{Context, Result};
use std::ffi::CString;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// An exclusively-held flock. The fd is opened without O_CLOEXEC so it
/// stays held across exec(3) into systemd-nspawn: the lock lives exactly
/// as long as the container process.
pub struct Lock {
    fd: i32,
}

impl Drop for Lock {
    fn drop(&mut self) {
        if self.fd >= 0 {
            unsafe { libc::close(self.fd) };
            self.fd = -1;
        }
    }
}

impl Lock {
    /// Try to take the exclusive lock. `Ok(None)` means someone else holds it.
    pub fn try_acquire(path: &Path) -> Result<Option<Lock>> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("creating {}", parent.display()))?;
        }
        let cstr = CString::new(path.as_os_str().as_bytes())
            .with_context(|| format!("lock path {} is not usable", path.display()))?;
        let fd = unsafe { libc::open(cstr.as_ptr(), libc::O_RDWR | libc::O_CREAT, 0o600) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error())
                .with_context(|| format!("opening lock {}", path.display()));
        }
        let r = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
        if r != 0 {
            let err = std::io::Error::last_os_error();
            unsafe { libc::close(fd) };
            if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
                return Ok(None);
            }
            return Err(err).with_context(|| format!("locking {}", path.display()));
        }
        Ok(Some(Lock { fd }))
    }

    /// Hand the lock to the exec'd container: keep the fd open forever,
    /// forgetting the guard so it is never closed.
    pub fn hand_to_container(mut self) {
        let fd = self.fd;
        self.fd = -1;
        std::mem::forget(self);
        let _ = fd;
    }

}

/// A disposable session directory: `$XDG_RUNTIME_DIR/profilo/sessions/`.
/// The rootfs is throwaway (`-x`); only `home` is interesting.
pub struct Session {
    pub id: String,
    pub dir: PathBuf,
    pub home: PathBuf,
}

pub fn create_session(sessions: &Path, tag: &str) -> Result<Session> {
    let id = format!("{tag}-{}", fsutil::unique_id());
    let dir = sessions.join(&id);
    let home = dir.join("home");
    fs::create_dir_all(&home).with_context(|| format!("creating {}", home.display()))?;
    Ok(Session { id, dir, home })
}

/// Remove session dirs that are unlocked and older than `min_age_secs`.
/// Returns how many were removed. The age guard avoids racing a session
/// that is being started right now.
pub fn gc_sessions(sessions: &Path, min_age_secs: u64) -> Result<usize> {
    let rd = match fs::read_dir(sessions) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => {
            return Err(e).with_context(|| format!("reading {}", sessions.display()))
        }
    };
    let now = SystemTime::now();
    let mut removed = 0;
    for entry in rd.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let age = fs::symlink_metadata(&dir)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok())
            .unwrap_or(Duration::from_secs(0));
        if age.as_secs() < min_age_secs {
            continue;
        }
        match Lock::try_acquire(&dir.join("lock"))? {
            Some(_l) => {
                let _ = fsutil::remove_tree(&dir);
                removed += 1;
            }
            None => { /* still in use */ }
        }
    }
    Ok(removed)
}

const BASH_PROFILE: &str = r#"# added by profilo
# login shells read this first; hand off to .bashrc like a normal setup.
[ -f ~/.bashrc ] && . ~/.bashrc
"#;

const BASHRC: &str = r#"# added by profilo
if [ -n "$PROFILO_PROFILE" ]; then
    case "$PS1" in
        *profilo*) ;;
        *) PS1="[profilo:$PROFILO_PROFILE] $PS1" ;;
    esac
fi
"#;

const ZSHRC: &str = r#"# added by profilo
if [[ -n "$PROFILO_PROFILE" && "$PS1" != *profilo* ]]; then
    PS1="[profilo:$PROFILO_PROFILE] $PS1"
fi
"#;

/// Write login shell startup files into a fresh home, unless the template
/// already provided its own. Prompt shows `[profilo:<name>]` from the
/// $PROFILO_PROFILE variable that profilo passes into the container.
pub fn seed_shell_rc(home: &Path) -> Result<()> {
    let files: &[(&str, &str)] = &[
        (".bash_profile", BASH_PROFILE),
        (".bashrc", BASHRC),
        (".zshrc", ZSHRC),
    ];
    for (name, content) in files {
        let p = home.join(name);
        if !p.exists() {
            fs::write(&p, content)
                .with_context(|| format!("writing {}", p.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::fsutil::testing::scratch;
    use super::*;

    #[test]
    fn lock_is_exclusive() {
        let root = scratch("lock");
        let p = root.join("lock");
        let l1 = Lock::try_acquire(&p).unwrap();
        assert!(l1.is_some());
        let l2 = Lock::try_acquire(&p).unwrap();
        assert!(l2.is_none());
        drop(l1);
        let l3 = Lock::try_acquire(&p).unwrap();
        assert!(l3.is_some());
    }

    #[test]
    fn lock_survives_handoff() {
        let root = scratch("lockexec");
        let p = root.join("lock");
        let l = Lock::try_acquire(&p).unwrap().unwrap();
        l.hand_to_container();
        // The fd is still held by this process, so a second acquire fails.
        assert!(Lock::try_acquire(&p).unwrap().is_none());
    }

    #[test]
    fn gc_removes_old_unlocked_only() {
        let root = scratch("gc");
        let sessions = root.join("sessions");

        // Old and unlocked: collected.
        let old = sessions.join("s-old");
        fs::create_dir_all(&old).unwrap();
        fsutil::set_mtime(&old, fmt_now_minus(3600)).unwrap();

        // Old but locked: kept.
        let busy = sessions.join("s-busy");
        fs::create_dir_all(&busy).unwrap();
        fsutil::set_mtime(&busy, fmt_now_minus(3600)).unwrap();
        let _guard = Lock::try_acquire(&busy.join("lock")).unwrap().unwrap();

        // Fresh: kept.
        let fresh = sessions.join("s-fresh");
        fs::create_dir_all(&fresh).unwrap();

        let removed = gc_sessions(&sessions, 60).unwrap();
        assert_eq!(removed, 1);
        assert!(!old.exists());
        assert!(busy.exists());
        assert!(fresh.exists());
    }

    fn fmt_now_minus(secs: u64) -> u64 {
        crate::fmt::now_secs().saturating_sub(secs)
    }
}
