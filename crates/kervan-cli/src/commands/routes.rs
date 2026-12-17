use std::process::{Command, ExitCode};

/// `kervan routes ..`: the routes live in the app, so the app prints them:
/// runs `cargo run --quiet -- kervan routes ..` in the current directory.
pub fn routes(args: &[String]) -> Result<ExitCode, String> {
    let status = Command::new("cargo")
        .args(["run", "--quiet", "--", "kervan", "routes"])
        .args(args)
        .status()
        .map_err(|e| format!("cannot run cargo: {e}"))?;
    Ok(if status.success() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
