use std::path::Path;
use std::process::ExitCode;

/// `kervan llm`: writes the guide of the `kervan` crate this project builds with to `LLM.md`.
pub fn llm(args: &[&str]) -> Result<ExitCode, String> {
    if !args.is_empty() {
        return Err("usage: kervan llm".to_string());
    }
    let located = crate::guide::locate(Path::new("."))?;
    println!("{}", crate::guide::update(&located)?);
    Ok(ExitCode::SUCCESS)
}
