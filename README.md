# profilo

Dev environments and program profiles using systemd-nspawn.

profilo keeps **images** (rootfs trees), **templates** (image plus settings
and an optional bootstrap) and **profiles** (persistent rootfs plus home),
and runs them as systemd-nspawn containers. It is designed to run
unprivileged where the system supports it, with a `--root` escape hatch
for everything else.

    profilo image pull fedora           # or: profilo image import fedora ./fedora.tar
    profilo new-template bobcorp fedora
    profilo new my-project -t bobcorp
    profilo shell my-project
    profilo run --profile my-project -- cargo test
    profilo shell -t bobcorp      # disposable, no profile

## How it works

**Rootfs persistence** is one of two modes:

- `reflink` (default): each profile owns a full copy of the image, made
  with `cp -a --reflink=auto`. On btrfs and XFS with reflink=1 this is an
  instant copy-on-write snapshot. profilo never falls back to a plain
  copy: where reflink is unavailable, `new` uses overlay persistence
  instead, and an explicit `--persistence reflink` is an error there.
- `overlay`: profiles share one read-only image; changes to the
  configured container paths (`/etc`, `/var`, `/usr` by default) land in
  per-profile overlay upper dirs, passed to nspawn as
  `--overlay=+<path>:<upper>:<path>` on a `--read-only` root. Nothing is
  copied, and package installs persist.

**Home**: each profile's `home/` is bind-mounted into the container at
`/root` with `rootidmap`, so container root and your host user agree on
file ownership: files created inside are yours on the host, editable from
your editor (`profilo home <name>` prints the path). Fresh homes get a
small `.bash_profile`/`.bashrc`/`.zshrc` that prefixes the prompt with
`[profilo:<name>]`.

**Templates** hold an image, user, shell, persistence mode, overlay
dirs, binds, environment, `extra_nspawn_args` and an optional
`bootstrap` command that runs once inside each fresh profile. Their
`<name>.home/` directory seeds new profile homes. Profiles are
self-contained: editing or removing a template later does not change
existing profiles.

**Disposable shells** (`profilo shell` without a name, or with
`-t <template>`) create a session directory under
`$XDG_RUNTIME_DIR/profilo/sessions/`, seed its home, and run the image
with nspawn `--ephemeral`, which snapshots the rootfs and discards it on
exit. Unlocked session directories older than `session_gc_age` are
collected automatically on every run; `profilo gc` forces it.

**Locking**: while a profile's container runs, profilo holds a lock
file whose file descriptor passes through exec(3) into nspawn, so the
lock lives exactly as long as the container. `profilo rm` refuses to
remove running profiles, and `profilo list` marks them.

**`profilo run`** pipes stdio through (`--console=pipe`), runs the
command as PID 2 (`--as-pid2`) and forwards the container's exit code.

## Layout

    ~/.local/share/profilo/
      images/<name>/            rootfs trees
      templates/<name>.toml     template settings
      templates/<name>.home/    seed home for new profiles
      profiles/<name>/
        profile.toml
        root/                   persistence = reflink
        overlays/<slug>/        persistence = overlay (upper dirs)
        home/                   persistent home
        lock                    held while the container runs
    ~/.config/profilo/config.toml
    $XDG_RUNTIME_DIR/profilo/sessions/<id>/   disposable sessions

## Commands

    profilo new <name> [-t <template>] [--image <image>]
        [--bind HOST[:CONT[:OPTIONS]]] [--bind-ro ...] [-E NAME=VALUE]
        [--user <user>] [--shell <shell>] [--persistence reflink|overlay]
        [--no-bootstrap]
    profilo new-template <name> [<image>] [--overlay-dir DIR] ...
        [--bootstrap <command>] [--bind ...] [-E ...] [--user ...] [--shell ...]
    profilo rm-template <name>
    profilo shell [<name>] [-t <template>] [--image <image>] [--ephemeral]
        [--boot] [--bind ...] [-E ...]          # `enter` is an alias
    profilo run [--profile <name>] [-t <template>] -- <command> [args...]
    profilo list [--templates] [--no-sizes]
    profilo rm <name>...
    profilo clone <src> <dst>
    profilo image import <name> <tarball-or-directory> [--force]
    profilo image pull <distro>[:<version>]|<url> [--name <image>] [--force]
        [--sha256 <hex>] [--no-verify] [--insecure]
    profilo image catalog
    profilo image list
    profilo image rm <name> [--force]         # refuses while profiles use it
    profilo home <name>
    profilo gc [--age <seconds>]
    profilo doctor
    profilo completions <bash|zsh|fish|...>

Global flags: `--root` (run nspawn through sudo), `--dry-run` (print
the nspawn invocation instead of running it), `--verbose`, `--config
<path>`, `--no-color`.

Inside containers profilo sets `PROFILO_PROFILE`, `PROFILO_IMAGE`,
`PROFILO_TEMPLATE` and `PROFILO_SESSION`, plus `TERM` and any configured
variables.

## Configuration

`~/.config/profilo/config.toml`, written with comments on first run:

    default_image = "fedora"            # for bare `new`/`shell` without -t/--image
    default_shell = "bash"
    default_user = "root"
    default_persistence = "reflink"      # or "overlay"
    network = "auto"                     # auto | private | veth | host (root mode)
    session_gc_age = 86400
    overlay_dirs = ["/etc", "/var", "/usr"]
    nspawn_extra_args = []
    sudo_program = "sudo"
    download_program = "curl"          # downloader for `image pull`

Templates live at `~/.local/share/profilo/templates/<name>.toml`:

    image = "fedora"
    shell = "zsh"
    persistence = "overlay"
    overlay_dirs = ["/etc", "/var", "/usr", "/opt"]
    binds = ["/work/bobcorp:/work"]
    binds_ro = ["/secrets:/secrets"]
    env = { PROFILO_CLIENT = "bobcorp", EDITOR = "vim" }
    bootstrap = "dnf install -y nodejs zsh"
    extra_nspawn_args = []

## Rootless operation

Unprivileged systemd-nspawn needs user namespaces plus two
socket-activated helpers:

    sudo systemctl enable --now systemd-nsresourced.socket systemd-mountfsd.socket

`profilo doctor` checks all of this, including a real rootless container
smoke test against your first imported image. Unprivileged containers get
isolated networking: loopback-only, or a veth link (with DHCP and routing
via systemd-networkd) when networkd is active on the host. `--root` runs
nspawn through sudo with the full feature set, including shared host
networking; note that privileged containers run as real root, so files
they create outside the idmapped home bind are host-root-owned.

## Getting rootfs images

Download a distro rootfs directly, distrobox-style:

    profilo image pull fedora
    profilo image pull ubuntu:24.04 --name noble
    profilo image pull arch
    profilo image pull https://example.com/rootfs.tar.xz --name mine

`profilo image catalog` lists the built-in distros and versions (Fedora,
Ubuntu, Alpine and Arch; with no version, the catalog default is used).
Pulls use curl (configurable with `download_program`), resume partial
downloads into `~/.local/share/profilo/cache/`, verify the SHA-256 against
upstream sums when published, and install the image only after successful
extraction. Use `--sha256 <hex>` to pin a checksum or `--no-verify` to
skip verification. Fedora's container-base OCI archives have their layers
applied in order.

Anything tar(1) can extract (docker exports, distro tarballs), or a plain
directory, can also be imported:

    docker create --name pf-export fedora:latest true
    docker export pf-export -o fedora.tar && docker rm pf-export
    profilo image import fedora fedora.tar

## Troubleshooting

- `Failed to allocate user namespace with 64K users: Timer expired` —
  nspawn's `AllocateUserRange` call to systemd-nsresourced is not being
  answered on this system (observed on systemd 259.10 with both sockets
  enabled, both for unprivileged and root callers). Check `journalctl -u
  systemd-nsresourced`, update systemd, and use `profilo --root` until
  the allocation works.
- `... Connection refused` for the same message — the two sockets above
  are not enabled.
- `mount` errors with `persistence = "overlay"` rootless — some
  kernels or policies refuse unprivileged overlay mounts over certain
  filesystems; use `reflink` or `--root`.
- `reflink` errors from `new` or `clone` — profilo never plain-copies a
  rootfs; the data filesystem has no reflink support, so new profiles use
  overlay persistence and cloning reflink profiles refuses.

## Testing

    cargo test

Unit tests cover the nspawn argv builder, config and template parsing,
name validation, locking, GC and path logic. Integration tests exercise
the compiled binary end-to-end against a fake `systemd-nspawn` on `$PATH`
that records its arguments. Set `PROFILO_TEST_TMP` to relocate test
scratch space if `/tmp` is not writable.
