//! `cargo xtask demo`: build the interface and server, then launch the seeded
//! throwaway demo installation (`web/demo/run.ts`).

use std::path::Path;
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

/// Builds the web assets and server binary (unless `skip_build`) and runs the
/// seeded demo until Ctrl-C.
pub fn run(root: &Path, args: &DemoArgs) -> Result<(), String> {
    let web_dir = root.join("web");
    if !args.skip_build {
        if !web_dir.join("node_modules").is_dir() {
            run_step("npm", &["ci"], &web_dir)?;
        }
        run_step("npm", &["run", "build"], &web_dir)?;
        run_step("cargo", &["build", "-p", "consolebook-server"], root)?;
    }
    let mut cmd = Command::new("npm");
    cmd.args(["run", "demo"]).current_dir(&web_dir);
    if let Some(port) = args.port {
        cmd.env("CONSOLEBOOK_DEMO_PORT", port.to_string());
    }
    let status = cmd
        .status()
        .map_err(|e| format!("failed to run `npm run demo`: {e}"))?;
    if !status.success() {
        return Err(format!("`npm run demo` exited with {status}"));
    }
    Ok(())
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
}
