//! `cargo xtask demo`: build the interface and server, then launch the seeded
//! throwaway demo installation (`web/demo/run.ts`).

use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Parsed flags for `cargo xtask demo`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DemoArgs {
    pub port: Option<u16>,
    pub skip_build: bool,
    pub help: bool,
}

pub const DEMO_USAGE: &str = "usage: cargo xtask demo [--port PORT] [--skip-build]

  --port PORT    loopback port for the demo server (default: 7770, or 0 for any free port)
  --skip-build   skip npm/cargo build steps and launch the demo directly";

/// Parses CLI arguments after `demo`.
pub fn parse_args(args: &[String]) -> Result<DemoArgs, String> {
    let mut out = DemoArgs::default();
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "-h" | "--help" => out.help = true,
            "--skip-build" => out.skip_build = true,
            "--port" => {
                let raw = it.next().ok_or("--port needs a PORT number")?;
                out.port = Some(parse_port(raw)?);
            }
            _ => match arg.strip_prefix("--port=") {
                Some(raw) => out.port = Some(parse_port(raw)?),
                None => return Err(format!("unknown argument: {arg}")),
            },
        }
    }
    Ok(out)
}

fn parse_port(raw: &str) -> Result<u16, String> {
    raw.parse::<u16>()
        .map_err(|_| format!("--port must be a port number (0-65535), not {raw:?}"))
}

/// Resolves the Cargo target directory used for `cargo build -p consolebook-server`.
/// Honors `CARGO_TARGET_DIR` (resolving relative paths against `root`, since
/// `cargo build` runs in `root`) and falls back to `<root>/target`.
#[must_use]
pub fn resolve_target_dir(root: &Path, env_target_dir: Option<&OsStr>) -> PathBuf {
    match env_target_dir.filter(|v| !v.is_empty()) {
        Some(raw) => {
            let path = PathBuf::from(raw);
            if path.is_absolute() {
                path
            } else {
                root.join(path)
            }
        }
        None => root.join("target"),
    }
}

/// Path to the debug `consolebook-server` executable inside `target_dir`.
#[must_use]
pub fn server_binary(target_dir: &Path) -> PathBuf {
    let name = format!("consolebook-server{}", env::consts::EXE_SUFFIX);
    target_dir.join("debug").join(name)
}

/// Runs a build step with inherited stdio, failing with context on non-zero exit.
fn run_step(program: &str, args: &[&str], dir: &Path) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .current_dir(dir)
        .status()
        .map_err(|e| format!("failed to run `{program} {}`: {e}", args.join(" ")))?;
    if !status.success() {
        return Err(format!(
            "`{program} {}` exited with {status}",
            args.join(" ")
        ));
    }
    Ok(())
}

/// Builds the web assets and server binary (unless `skip_build`) and launches
/// `web/demo/run.ts` directly.
///
/// On Unix, replaces the `xtask` process with `node demo/run.ts` via `exec` so
/// SIGINT and SIGTERM go directly to the demo runner and wait for its scratch
/// cleanup before exiting.
pub fn run(root: &Path, args: &DemoArgs) -> Result<(), String> {
    let web_dir = root.join("web");
    let target_dir = resolve_target_dir(root, env::var_os("CARGO_TARGET_DIR").as_deref());
    let binary = server_binary(&target_dir);

    if !args.skip_build {
        if !web_dir.join("node_modules").is_dir() {
            run_step("npm", &["ci"], &web_dir)?;
        }
        run_step("npm", &["run", "build"], &web_dir)?;
        let target_arg = target_dir.to_string_lossy().into_owned();
        run_step(
            "cargo",
            &[
                "build",
                "-p",
                "consolebook-server",
                "--target-dir",
                &target_arg,
            ],
            root,
        )?;
    }

    let mut cmd = Command::new("node");
    cmd.args(["demo/run.ts"])
        .current_dir(&web_dir)
        .env("CONSOLEBOOK_DEMO_BINARY", &binary);
    if let Some(port) = args.port {
        cmd.env("CONSOLEBOOK_DEMO_PORT", port.to_string());
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let err = cmd.exec();
        Err(format!("failed to exec `node demo/run.ts`: {err}"))
    }
    #[cfg(not(unix))]
    {
        let status = cmd
            .status()
            .map_err(|e| format!("failed to run `node demo/run.ts`: {e}"))?;
        if !status.success() {
            return Err(format!("`node demo/run.ts` exited with {status}"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn default_args_build_and_use_default_port() {
        assert_eq!(parse_args(&words(&[])), Ok(DemoArgs::default()));
    }

    #[test]
    fn parses_port_forms_and_skip_build() {
        assert_eq!(
            parse_args(&words(&["--port", "8080", "--skip-build"])),
            Ok(DemoArgs {
                port: Some(8080),
                skip_build: true,
                help: false,
            })
        );
        assert_eq!(
            parse_args(&words(&["--port=0"])),
            Ok(DemoArgs {
                port: Some(0),
                skip_build: false,
                help: false,
            })
        );
    }

    #[test]
    fn rejects_invalid_ports_and_unknown_flags() {
        assert!(parse_args(&words(&["--port"])).is_err());
        assert!(parse_args(&words(&["--port", "not-a-port"])).is_err());
        assert!(parse_args(&words(&["--port=70000"])).is_err());
        assert!(parse_args(&words(&["--bogus"])).is_err());
    }

    #[test]
    fn resolves_target_dir_and_server_binary() {
        let root = Path::new("/repo");
        assert_eq!(
            resolve_target_dir(root, None),
            PathBuf::from("/repo/target")
        );
        assert_eq!(
            resolve_target_dir(root, Some(OsStr::new(""))),
            PathBuf::from("/repo/target")
        );
        assert_eq!(
            resolve_target_dir(root, Some(OsStr::new("custom-target"))),
            PathBuf::from("/repo/custom-target")
        );
        assert_eq!(
            resolve_target_dir(root, Some(OsStr::new("/var/cache/cargo-target"))),
            PathBuf::from("/var/cache/cargo-target")
        );
        let bin = server_binary(Path::new("/var/cache/cargo-target"));
        assert_eq!(
            bin,
            PathBuf::from(format!(
                "/var/cache/cargo-target/debug/consolebook-server{}",
                env::consts::EXE_SUFFIX
            ))
        );
    }
}
