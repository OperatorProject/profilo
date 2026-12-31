//! Command line interface definitions.

use clap::{Parser, Subcommand};
use clap_complete::Shell;
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(
    name = "profilo",
    version,
    about = "Dev environments and program profiles using systemd-nspawn",
    after_help = "Run `profilo doctor` to check what works on this machine."
)]
pub struct Cli {
    /// Alternate config file
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Run systemd-nspawn through sudo (privileged mode)
    #[arg(long, global = true)]
    pub root: bool,

    /// Print the systemd-nspawn invocation instead of running it
    #[arg(long, global = true)]
    pub dry_run: bool,

    /// More detail (also prints the nspawn invocation)
    #[arg(short, long, global = true)]
    pub verbose: bool,

    /// Disable colored output
    #[arg(long, global = true)]
    pub no_color: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Create a new persistent profile
    New {
        name: String,
        /// Base the profile on this template
        #[arg(short, long)]
        template: Option<String>,
        /// Image to run (overrides the template and config image)
        #[arg(long)]
        image: Option<String>,
        /// Bind mount, HOST[:CONTAINER[:OPTIONS]] (repeatable)
        #[arg(long, value_name = "HOST[:CONT[:OPTIONS]]")]
        bind: Vec<String>,
        /// Read-only bind mount (repeatable)
        #[arg(long, value_name = "HOST[:CONT[:OPTIONS]]")]
        bind_ro: Vec<String>,
        /// Container environment variable NAME=VALUE (repeatable)
        #[arg(short = 'E', long, value_name = "NAME=VALUE")]
        setenv: Vec<String>,
        /// User inside the profile's containers
        #[arg(long)]
        user: Option<String>,
        /// Login shell inside the profile
        #[arg(long)]
        shell: Option<String>,
        /// Rootfs persistence: "reflink" or "overlay"
        #[arg(long)]
        persistence: Option<String>,
        /// Skip the template's bootstrap command
        #[arg(long)]
        no_bootstrap: bool,
    },

    /// Create a new template
    NewTemplate {
        name: String,
        /// Image for new profiles (defaults to the config default_image)
        image: Option<String>,
        /// User inside new profiles
        #[arg(long)]
        user: Option<String>,
        /// Login shell for new profiles
        #[arg(long)]
        shell: Option<String>,
        /// Rootfs persistence for new profiles: "reflink" or "overlay"
        #[arg(long)]
        persistence: Option<String>,
        /// Writable overlay for a container path, overlay mode (repeatable)
        #[arg(long = "overlay-dir", value_name = "DIR")]
        overlay_dirs: Vec<String>,
        /// Bind mount for new profiles (repeatable)
        #[arg(long, value_name = "HOST[:CONT[:OPTIONS]]")]
        bind: Vec<String>,
        /// Read-only bind mount for new profiles (repeatable)
        #[arg(long, value_name = "HOST[:CONT[:OPTIONS]]")]
        bind_ro: Vec<String>,
        /// Container environment variable for new profiles (repeatable)
        #[arg(short = 'E', long, value_name = "NAME=VALUE")]
        setenv: Vec<String>,
        /// Command run once inside each fresh profile
        #[arg(long)]
        bootstrap: Option<String>,
    },

    /// Remove a template
    RmTemplate { name: String },

    /// Open a shell in a profile, or a disposable one
    #[command(alias = "enter")]
    Shell {
        /// Profile to enter; omit for a disposable shell
        name: Option<String>,
        /// Disposable shell based on this template
        #[arg(short, long)]
        template: Option<String>,
        /// Image for a disposable shell
        #[arg(long)]
        image: Option<String>,
        /// Bind mount for this session (repeatable)
        #[arg(long, value_name = "HOST[:CONT[:OPTIONS]]")]
        bind: Vec<String>,
        /// Read-only bind mount for this session (repeatable)
        #[arg(long, value_name = "HOST[:CONT[:OPTIONS]]")]
        bind_ro: Vec<String>,
        /// Container environment variable for this session (repeatable)
        #[arg(short = 'E', long, value_name = "NAME=VALUE")]
        setenv: Vec<String>,
        /// Run the profile's rootfs as a throwaway snapshot; the home persists
        #[arg(long)]
        ephemeral: bool,
        /// Boot the image's init system instead of a shell
        #[arg(long)]
        boot: bool,
    },

    /// Run a command in a profile or a disposable container
    Run {
        /// Profile to run the command in
        #[arg(short, long)]
        profile: Option<String>,
        /// Disposable container based on this template
        #[arg(short, long)]
        template: Option<String>,
        /// Image for a disposable container
        #[arg(long)]
        image: Option<String>,
        /// Bind mount for this run (repeatable)
        #[arg(long, value_name = "HOST[:CONT[:OPTIONS]]")]
        bind: Vec<String>,
        /// Read-only bind mount for this run (repeatable)
        #[arg(long, value_name = "HOST[:CONT[:OPTIONS]]")]
        bind_ro: Vec<String>,
        /// Container environment variable for this run (repeatable)
        #[arg(short = 'E', long, value_name = "NAME=VALUE")]
        setenv: Vec<String>,
        /// Command and arguments (put `--` before them)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        cmd: Vec<String>,
    },

    /// List profiles
    List {
        /// List templates instead of profiles
        #[arg(long)]
        templates: bool,
        /// Skip size computation
        #[arg(long)]
        no_sizes: bool,
    },

    /// Remove profiles
    Rm { names: Vec<String> },

    /// Clone a profile
    Clone { src: String, dst: String },

    /// Manage rootfs images
    Image {
        #[command(subcommand)]
        cmd: ImageCmd,
    },

    /// Print the host path of a profile's home directory
    Home { name: String },

    /// Clean up stale disposable sessions
    Gc {
        /// Minimum age in seconds (default from config)
        #[arg(long)]
        age: Option<u64>,
    },

    /// Check what profilo can do on this machine
    Doctor,

    /// Generate shell completions
    Completions { shell: Shell },
}

#[derive(Subcommand, Debug)]
pub enum ImageCmd {
    /// Import a rootfs from a tarball (any compression) or a directory
    Import {
        name: String,
        path: PathBuf,
        /// Replace an existing image
        #[arg(long)]
        force: bool,
    },
    /// List imported images
    List,
    /// Download a distro rootfs (e.g. `fedora`, `ubuntu:24.04`) or a tarball URL
    Pull {
        /// Distro name (`fedora`, `ubuntu:24.04`, ...) or a rootfs tarball URL
        target: String,
        /// Image name (inferred from the target when omitted)
        #[arg(long)]
        name: Option<String>,
        /// Replace an existing image
        #[arg(long)]
        force: bool,
        /// Skip SHA-256 verification against upstream sums
        #[arg(long)]
        no_verify: bool,
        /// Expected SHA-256 of the tarball (overrides upstream sums)
        #[arg(long)]
        sha256: Option<String>,
        /// Allow insecure TLS connections (curl -k)
        #[arg(long)]
        insecure: bool,
    },
    /// List the built-in distro catalog
    Catalog,
    /// Remove an image
    Rm {
        name: String,
        /// Remove even if profiles still reference it
        #[arg(long)]
        force: bool,
    },
}
