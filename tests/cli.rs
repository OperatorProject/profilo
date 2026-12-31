//! End-to-end tests that exercise the profilo binary against a fake
//! systemd-nspawn shim on $PATH. Set $PROFILO_TEST_TMP to relocate scratch
//! space if /tmp is not writable.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn test_base() -> PathBuf {
    let base = std::env::var_os("PROFILO_TEST_TMP")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let d = base.join(format!(
        "profilo-it-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&d).unwrap();
    d
}

struct Env {
    root: PathBuf,
}

impl Env {
    fn new(tag: &str, config: &str) -> Env {
        let root = test_base();
        for d in ["data", "runtime", "config/profilo", "bin", tag] {
            fs::create_dir_all(root.join(d)).unwrap();
        }

        // A fake systemd-nspawn that records its argv and exits 0.
        let shim = root.join("bin/systemd-nspawn");
        fs::write(
            &shim,
            "#!/bin/bash\nprintf '%s\\n' \"$@\" > \"$FAKE_NSPAWN_OUT\"\nexit ${FAKE_NSPAWN_EXIT:-0}\n",
        )
        .unwrap();
        set_exec(&shim);

        fs::write(root.join("config/profilo/config.toml"), config).unwrap();

        // A tiny source tree to import as an image.
        let src = root.join(tag).join("tiny-src");
        fs::create_dir_all(src.join("etc")).unwrap();
        fs::write(src.join("etc/os-release"), "ID=tiny\n").unwrap();

        Env { root }
    }

    fn tiny_src(&self) -> String {
        let dir = self
            .root
            .read_dir()
            .unwrap()
            .flatten()
            .find(|e| e.path().join("tiny-src/etc/os-release").is_file())
            .unwrap()
            .path()
            .join("tiny-src")
            .to_string_lossy()
            .into_owned();
        dir
    }

    /// Import the tiny source tree as image "tiny".
    fn import_tiny(&self) -> Output {
        let src = self.tiny_src();
        self.run(&["image", "import", "tiny", src.as_str()])
    }

    fn profilo(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_profilo"));
        c.args(args)
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("XDG_CONFIG_HOME", self.root.join("config"))
            .env("XDG_RUNTIME_DIR", self.root.join("runtime"))
            .env("NO_COLOR", "1")
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    self.root.join("bin").display(),
                    std::env::var("PATH").unwrap_or_default()
                ),
            );
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.profilo(args).output().unwrap()
    }

    /// Run profilo with the nspawn shim recording its argv.
    fn run_record(&self, tag: &str, args: &[&str]) -> (Output, String) {
        let out_file = self.root.join(format!("argv-{tag}"));
        let mut c = self.profilo(args);
        c.env("FAKE_NSPAWN_OUT", &out_file);
        let o = c.output().unwrap();
        let argv = fs::read_to_string(&out_file).unwrap_or_default();
        (o, argv)
    }

    fn must(&self, o: &Output, what: &str) {
        assert!(
            o.status.success(),
            "{what} failed (exit {:?}): {}",
            o.status.code(),
            String::from_utf8_lossy(&o.stderr)
        );
    }

    fn data(&self, rest: &str) -> String {
        self.root
            .join("data/profilo")
            .join(rest)
            .display()
            .to_string()
    }
}

#[cfg(unix)]
fn set_exec(p: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
}

const CFG: &str = "default_image = \"tiny\"\ndefault_persistence = \"overlay\"\nnetwork = \"private\"\ndefault_shell = \"bash\"\n";
const CFG_REFLINK: &str =
    "default_image = \"tiny\"\ndefault_persistence = \"reflink\"\nnetwork = \"private\"\n";

#[test]
fn new_and_shell_dry_run() {
    let e = Env::new("basic", CFG);
    let out = e.import_tiny();
    e.must(&out, "image import");
    assert!(e.data("images/tiny/etc/os-release").len() > 0);
    assert!(PathBuf::from(e.data("images/tiny/etc/os-release")).is_file());

    let out = e.run(&["new", "proj", "--image", "tiny"]);
    e.must(&out, "profilo new");
    assert!(PathBuf::from(e.data("profiles/proj/profile.toml")).is_file());
    assert!(PathBuf::from(e.data("profiles/proj/overlays/etc")).is_dir());
    assert!(PathBuf::from(e.data("profiles/proj/home/.bashrc")).is_file());

    let out = e.run(&["--dry-run", "shell", "proj"]);
    e.must(&out, "dry-run shell");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--machine=profilo-proj"), "{err}");
    assert!(err.contains("--register=no"), "{err}");
    assert!(err.contains("--private-network"), "{err}");
    assert!(err.contains("--read-only"), "{err}");
    assert!(err.contains("--overlay=+/etc:"), "{err}");
    assert!(err.contains("--bind="), "{err}");
    assert!(err.contains("/root:rootidmap"), "{err}");
    assert!(err.contains("images/tiny"), "{err}");
    assert!(err.contains("bash"), "{err}");
    assert!(err.contains("--setenv=PROFILO_PROFILE=proj"), "{err}");
    assert!(!err.contains("profiles/proj/root"), "{err}");

    // Running again through the shim: real exec path, exit code forwarded.
    let (out, argv) = e.run_record("exec1", &["run", "-p", "proj", "--", "/bin/true", "arg1"]);
    e.must(&out, "run via shim");
    assert!(argv.contains("--console=pipe"), "{argv}");
    assert!(argv.contains("--as-pid2"), "{argv}");
    assert!(argv.contains("/bin/true"), "{argv}");
    assert!(argv.contains("arg1"), "{argv}");
}

#[test]
fn run_forwards_exit_code() {
    let e = Env::new("exitcode", CFG);
    e.import_tiny();
    e.run(&["new", "proj", "--image", "tiny"]);

    let mut c = e.profilo(&["run", "-p", "proj", "--", "/bin/true"]);
    c.env("FAKE_NSPAWN_EXIT", "42");
    let out = c.output().unwrap();
    assert_eq!(out.status.code(), Some(42));
}

#[test]
fn running_profiles_refuse_operations() {
    let e = Env::new("locks", CFG);
    e.import_tiny();
    e.run(&["new", "proj", "--image", "tiny"]);

    // Hold the profile lock like a running container would.
    use std::os::fd::AsRawFd;
    let lock = fs::File::create(e.data("profiles/proj/lock")).unwrap();
    unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };

    let out = e.run(&["run", "-p", "proj", "--", "/bin/true"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("already running"));

    let out = e.run(&["rm", "proj"]);
    assert!(!out.status.success());

    // dry-run does not need the lock
    let out = e.run(&["--dry-run", "shell", "proj"]);
    e.must(&out, "dry-run with lock held");

    drop(lock);
    let out = e.run(&["rm", "proj"]);
    e.must(&out, "rm after unlock");
    assert!(!PathBuf::from(e.data("profiles/proj")).exists());
}

#[test]
fn overlay_mode() {
    let e = Env::new("overlay", CFG);
    e.import_tiny();
    let out = e.run(&["new", "proj", "--image", "tiny"]);
    e.must(&out, "overlay new");
    assert!(PathBuf::from(e.data("profiles/proj/overlays/etc")).is_dir());
    assert!(PathBuf::from(e.data("profiles/proj/overlays/usr")).is_dir());
    assert!(PathBuf::from(e.data("profiles/proj/overlays/var")).is_dir());

    let out = e.run(&["--dry-run", "shell", "proj"]);
    e.must(&out, "overlay dry-run");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--read-only"), "{err}");
    assert!(err.contains("--overlay=+/etc:"), "{err}");
    assert!(err.contains(":/etc"), "{err}");
    assert!(err.contains(":/usr"), "{err}");
    assert!(err.contains(":/var"), "{err}");
    assert!(!err.contains("profiles/proj/root"), "{err}");
}

#[test]
fn templates_and_bootstrap() {
    let e = Env::new("templates", CFG);
    e.import_tiny();

    let out = e.run(&[
        "new-template",
        "bobcorp",
        "tiny",
        "--setenv",
        "CLIENT=bobcorp",
        "--bootstrap",
        "/bin/true",
    ]);
    e.must(&out, "new-template");
    assert!(PathBuf::from(e.data("templates/bobcorp.toml")).is_file());
    assert!(PathBuf::from(e.data("templates/bobcorp.home/.bashrc")).is_file());

    let out = e.run(&["new", "myproj", "-t", "bobcorp"]);
    e.must(&out, "new from template");
    let toml = fs::read_to_string(e.data("profiles/myproj/profile.toml")).unwrap();
    assert!(toml.contains("bobcorp"), "{toml}");
    assert!(toml.contains("CLIENT"), "{toml}");
    assert!(toml.contains("bootstrap_done = true"), "{toml}");

    let out = e.run(&["--dry-run", "shell", "myproj"]);
    e.must(&out, "shell from template profile");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("--setenv=CLIENT=bobcorp"), "{err}");

    // Disposable template shell.
    let out = e.run(&["--dry-run", "shell", "-t", "bobcorp"]);
    e.must(&out, "disposable template shell");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("-x"), "{err}");
    assert!(err.contains("--setenv=PROFILO_TEMPLATE=bobcorp"), "{err}");
    assert!(err.contains("--setenv=PROFILO_SESSION="), "{err}");

    let out = e.run(&["list", "--templates"]);
    e.must(&out, "list templates");
    assert!(String::from_utf8_lossy(&out.stdout).contains("bobcorp"));

    // Profiles are self-contained: they survive template removal.
    let out = e.run(&["rm-template", "bobcorp"]);
    e.must(&out, "rm-template");
    let out = e.run(&["--dry-run", "shell", "myproj"]);
    e.must(&out, "shell after template removal");
}

#[test]
fn disposable_shell_and_gc() {
    let e = Env::new("disposable", CFG);
    e.import_tiny();

    let out = e.run(&["--dry-run", "shell"]);
    e.must(&out, "disposable shell");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("-x"), "{err}");
    assert!(err.contains("sessions/"), "{err}");

    let sessions = PathBuf::from(
        e.root
            .join("runtime/profilo/sessions")
            .display()
            .to_string(),
    );
    let count = fs::read_dir(&sessions).unwrap().flatten().count();
    assert_eq!(count, 1);
    let session_dir = fs::read_dir(&sessions)
        .unwrap()
        .flatten()
        .next()
        .unwrap()
        .path();
    assert!(session_dir.join("home/.bashrc").is_file());

    // gc --age 0 collects it.
    let out = e.run(&["gc", "--age", "0"]);
    e.must(&out, "gc");
    assert_eq!(
        fs::read_dir(&sessions)
            .map(|rd| rd.flatten().count())
            .unwrap_or(0),
        0
    );

    // `run --` without a profile name must not eat the first command word.
    let out = e.run(&["--dry-run", "run", "--", "cargo", "test"]);
    e.must(&out, "disposable run");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("-x"), "{err}");
    assert!(err.contains("cargo test"), "{err}");
}

#[test]
fn list_clone_home_and_image_guard() {
    let e = Env::new("list", CFG);
    e.import_tiny();
    e.run(&["new", "a", "--image", "tiny"]);
    e.run(&["new", "b", "--image", "tiny"]);

    let out = e.run(&["list"]);
    e.must(&out, "list");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("profiles:"), "{stdout}");
    assert!(stdout.contains("  a "), "{stdout}");
    assert!(stdout.contains("  b "), "{stdout}");

    let out = e.run(&["clone", "b", "c"]);
    e.must(&out, "clone");
    assert!(PathBuf::from(e.data("profiles/c/overlays/etc")).is_dir());
    assert!(PathBuf::from(e.data("profiles/c/home/.bashrc")).is_file());

    let out = e.run(&["home", "b"]);
    e.must(&out, "home");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("profiles/b/home"), "{stdout}");

    // image rm is guarded while profiles reference it
    let out = e.run(&["image", "rm", "tiny"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("used by profiles"));
    let out = e.run(&["image", "rm", "tiny", "--force"]);
    e.must(&out, "image rm force");
    assert!(!PathBuf::from(e.data("images/tiny")).exists());

    // shell of a profile with a missing image fails clearly
    let out = e.run(&["--dry-run", "shell", "b"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("not found"));

    let out = e.run(&["rm", "a", "b", "c"]);
    e.must(&out, "rm all");
}

#[test]
fn bad_names_and_missing_things() {
    let e = Env::new("errors", CFG);
    e.import_tiny();

    for bad in ["../etc", "a:b", "-x", ".hidden"] {
        let out = e.run(&["new", bad, "--image", "tiny"]);
        assert!(!out.status.success(), "name {bad:?} should be rejected");
    }
    let out = e.run(&["shell", "nope"]);
    assert!(!out.status.success());
    let src = e.tiny_src();
    let out = e.run(&["image", "import", "../evil", src.as_str()]);
    assert!(!out.status.success());
}

#[test]
fn config_is_created_on_first_run() {
    let e = Env::new("config", "");
    let cfg_path = e.root.join("config/profilo/config.toml");
    fs::remove_file(&cfg_path).unwrap();

    let out = e.run(&["list"]);
    e.must(&out, "first run");
    let cfg = fs::read_to_string(&cfg_path).unwrap();
    assert!(cfg.contains("default_persistence"), "{cfg}");
    assert!(cfg.contains("profilo image import"), "{cfg}");
}

#[test]
fn completions_and_doctor_smoke() {
    let e = Env::new("misc", CFG);
    let out = e.run(&["completions", "bash"]);
    e.must(&out, "completions");
    assert!(String::from_utf8_lossy(&out.stdout).contains("profilo"));

    let out = e.run(&["doctor"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("profilo doctor"), "{stdout}");
    assert!(stdout.contains("systemd-nspawn"), "{stdout}");

    let out = e.run(&["--version"]);
    e.must(&out, "version");
    let out = e.run(&["--help"]);
    e.must(&out, "help");
    assert!(String::from_utf8_lossy(&out.stdout).contains("Open a shell in a profile"));
}

#[test]
fn reflink_mode_or_fallback() {
    let e = Env::new("reflink", CFG_REFLINK);
    e.import_tiny();

    if supports_reflink(&e.root.join("data")) {
        let out = e.run(&["new", "proj", "--image", "tiny"]);
        e.must(&out, "new with default reflink");
        assert!(PathBuf::from(e.data("profiles/proj/root/etc/os-release")).is_file());
        let toml = fs::read_to_string(e.data("profiles/proj/profile.toml")).unwrap();
        assert!(toml.contains("reflink"), "{toml}");

        let out = e.run(&["new", "p2", "--image", "tiny", "--persistence", "reflink"]);
        e.must(&out, "explicit reflink");
        let out = e.run(&["clone", "p2", "p3"]);
        e.must(&out, "clone reflink profile");
    } else {
        // Explicit reflink where unsupported is an error, never a plain copy.
        let out = e.run(&["new", "proj", "--image", "tiny", "--persistence", "reflink"]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("reflink"));

        // The implicit default falls back to overlay.
        let out = e.run(&["new", "proj", "--image", "tiny"]);
        e.must(&out, "fallback to overlay");
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(combined.contains("overlay persistence"), "{combined}");
        assert!(PathBuf::from(e.data("profiles/proj/overlays/etc")).is_dir());
        assert!(!PathBuf::from(e.data("profiles/proj/root")).exists());
        let toml = fs::read_to_string(e.data("profiles/proj/profile.toml")).unwrap();
        assert!(toml.contains("overlay"), "{toml}");

        let out = e.run(&["clone", "proj", "proj2"]);
        e.must(&out, "clone overlay profile");
        assert!(PathBuf::from(e.data("profiles/proj2/overlays/etc")).is_dir());
    }
}

#[test]
fn image_pull_and_catalog() {
    let e = Env::new("pull", CFG);
    let src = e.root.join("pull-src");
    // A plain rootfs tarball (ubuntu-base shape).
    let rootfs = src.join("rootfs");
    fs::create_dir_all(rootfs.join("etc")).unwrap();
    fs::create_dir_all(rootfs.join("usr/bin")).unwrap();
    fs::write(rootfs.join("etc/os-release"), "ID=pulled\n").unwrap();
    fs::write(rootfs.join("usr/bin/sh"), "x").unwrap();
    let plain = src.join("ubuntu-base-24.04.4-base-amd64.tar.gz");
    assert!(Command::new("tar")
        .args(["-czf"])
        .arg(&plain)
        .arg("-C")
        .arg(&rootfs)
        .arg(".")
        .status()
        .unwrap()
        .success());
    let sha256_of = |p: &Path| -> String {
        let o = Command::new("sha256sum").arg(p).output().unwrap();
        assert!(o.status.success());
        String::from_utf8_lossy(&o.stdout)
            .split_whitespace()
            .next()
            .unwrap()
            .to_string()
    };
    let sums = src.join("SHA256SUMS");
    fs::write(
        &sums,
        format!(
            "{}  ubuntu-base-24.04.4-base-amd64.tar.gz\n",
            sha256_of(&plain)
        ),
    )
    .unwrap();
    // An Arch-shaped tarball: rootfs nested under one top-level directory.
    let arch_root = src.join("arch-src/root.x86_64");
    fs::create_dir_all(arch_root.join("etc")).unwrap();
    fs::create_dir_all(arch_root.join("usr/bin")).unwrap();
    fs::write(arch_root.join("etc/os-release"), "ID=arch\n").unwrap();
    let arch_tar = src.join("archlinux-bootstrap-x86_64.tar.zst");
    assert!(Command::new("tar")
        .arg("--zstd")
        .args(["-cf"])
        .arg(&arch_tar)
        .arg("-C")
        .arg(src.join("arch-src"))
        .arg("root.x86_64")
        .status()
        .unwrap()
        .success());
    // A two-layer OCI archive (Fedora container-base shape), layer 2
    // whiteouts a file from layer 1.
    let layer1 = src.join("layer1");
    fs::create_dir_all(layer1.join("etc")).unwrap();
    fs::create_dir_all(layer1.join("usr/bin")).unwrap();
    fs::write(layer1.join("etc/os-release"), "ID=oci\n").unwrap();
    fs::write(layer1.join("etc/stale"), "old\n").unwrap();
    let layer2 = src.join("layer2");
    fs::create_dir_all(layer2.join("etc")).unwrap();
    fs::write(layer2.join("etc/os-release"), "ID=oci2\n").unwrap();
    fs::write(layer2.join("etc/.wh.stale"), "").unwrap();
    let blob1 = src.join("blob1.tar.gz");
    let blob2 = src.join("blob2.tar.gz");
    for (tree, blob) in [(&layer1, &blob1), (&layer2, &blob2)] {
        assert!(Command::new("tar")
            .args(["-czf"])
            .arg(blob)
            .arg("-C")
            .arg(tree)
            .arg(".")
            .status()
            .unwrap()
            .success());
    }
    let hex1 = sha256_of(&blob1);
    let hex2 = sha256_of(&blob2);
    let manifest = format!(
        "{{\"layers\":[{{\"digest\":\"sha256:{hex1}\"}},{{\"digest\":\"sha256:{hex2}\"}}]}}"
    );
    let manifest_hex = "a".repeat(64);
    let oci_dir = src.join("ocidir/blobs/sha256");
    fs::create_dir_all(&oci_dir).unwrap();
    fs::copy(&blob1, oci_dir.join(&hex1)).unwrap();
    fs::copy(&blob2, oci_dir.join(&hex2)).unwrap();
    fs::write(oci_dir.join(&manifest_hex), &manifest).unwrap();
    fs::write(
        src.join("ocidir/index.json"),
        format!("{{\"manifests\":[{{\"digest\":\"sha256:{manifest_hex}\"}}]}}"),
    )
    .unwrap();
    let oci_tar = src.join("img.oci.tar");
    assert!(Command::new("tar")
        .args(["-cf"])
        .arg(&oci_tar)
        .arg("-C")
        .arg(src.join("ocidir"))
        .arg("blobs")
        .arg("index.json")
        .status()
        .unwrap()
        .success());
    // A fake curl on PATH: downloads copy $FAKE_CURL_ARCHIVE to -o dest,
    // sums fetches print $FAKE_CURL_SUMS.
    let curl = e.root.join("bin/curl");
    fs::write(
        &curl,
        r#"#!/bin/bash
out=""
prev=""
for a in "$@"; do
  if [ "$prev" = "-o" ]; then out="$a"; fi
  prev="$a"
done
url=""
for a in "$@"; do url="$a"; done
case "$url" in
  *SHA256SUMS*|*CHECKSUM*|*.sha256|*sha256sums*)
    cat "$FAKE_CURL_SUMS"
    ;;
  *)
    if [ -n "$out" ]; then cp "$FAKE_CURL_ARCHIVE" "$out"; else cat "$FAKE_CURL_ARCHIVE"; fi
    ;;
esac
"#,
    )
    .unwrap();
    set_exec(&curl);
    let run_pull = |args: &[&str], archive: &Path, sums_file: &Path| -> Output {
        let mut c = e.profilo(args);
        c.env("FAKE_CURL_ARCHIVE", archive);
        c.env("FAKE_CURL_SUMS", sums_file);
        c.output().unwrap()
    };
    // Catalog listing.
    let out = e.run(&["image", "catalog"]);
    e.must(&out, "image catalog");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("fedora:"), "{stdout}");
    assert!(stdout.contains("ubuntu:"), "{stdout}");
    assert!(stdout.contains("arch:"), "{stdout}");
    // Unknown distro: clear error, nothing downloaded.
    let out = e.run(&["image", "pull", "plan9"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown distro"));
    // Catalog pull by distro:version, name inferred, sums verified.
    let out = run_pull(&["image", "pull", "ubuntu:24.04"], &plain, &sums);
    e.must(&out, "pull ubuntu:24.04");
    let osr = e.data("images/ubuntu-24.04/etc/os-release");
    assert_eq!(fs::read_to_string(&osr).unwrap(), "ID=pulled\n");
    assert!(PathBuf::from(e.data("cache/ubuntu-base-24.04.4-base-amd64.tar.gz")).is_file());
    // Second pull without --force refuses.
    let out = run_pull(&["image", "pull", "ubuntu:24.04"], &plain, &sums);
    assert!(!out.status.success());
    assert!(outstderr_of(&out).contains("already exists"));
    // OCI archive by file:// URL with an explicit name.
    let oci_url = format!("file://{}", oci_tar.display());
    let out = run_pull(
        &["image", "pull", &oci_url, "--name", "ociimg"],
        &oci_tar,
        &sums,
    );
    e.must(&out, "pull oci url");
    assert_eq!(
        fs::read_to_string(e.data("images/ociimg/etc/os-release")).unwrap(),
        "ID=oci2\n"
    );
    assert!(!PathBuf::from(e.data("images/ociimg/etc/stale")).exists());
    assert!(!PathBuf::from(e.data("images/ociimg/etc/.wh.stale")).exists());
    // Nested tarball (Arch shape) is flattened.
    let arch_url = format!("file://{}", arch_tar.display());
    let out = run_pull(
        &["image", "pull", &arch_url, "--name", "archimg"],
        &arch_tar,
        &sums,
    );
    e.must(&out, "pull arch url");
    assert_eq!(
        fs::read_to_string(e.data("images/archimg/etc/os-release")).unwrap(),
        "ID=arch\n"
    );
    // A wrong --sha256 keeps no image.
    let out = run_pull(
        &[
            "image",
            "pull",
            &arch_url,
            "--name",
            "badimg",
            "--sha256",
            &"0".repeat(64),
        ],
        &arch_tar,
        &sums,
    );
    assert!(!out.status.success());
    assert!(!PathBuf::from(e.data("images/badimg")).exists());
}

fn outstderr_of(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}
/// Whether the filesystem holding `dir` supports reflink (FICLONE).
fn supports_reflink(dir: &Path) -> bool {
    use std::os::fd::AsRawFd;
    let a = dir.join("refprobe-a");
    let b = dir.join("refprobe-b");
    let ok = (|| {
        let fa = fs::File::create(&a).ok()?;
        let fb = fs::File::create(&b).ok()?;
        Some(unsafe { libc::ioctl(fb.as_raw_fd(), 0x40049409, fa.as_raw_fd()) } == 0)
    })()
    .unwrap_or(false);
    let _ = fs::remove_file(&a);
    let _ = fs::remove_file(&b);
    ok
}
