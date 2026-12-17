use std::path::Path;
use std::process::ExitCode;

/// `kervan llm`: prints where the guide of the `kervan` crate this project builds with is, and
/// writes the pointer `LLM.md` when the project has none or keeps an old full copy.
pub fn llm(args: &[&str]) -> Result<ExitCode, String> {
    if !args.is_empty() {
        return Err("usage: kervan llm".to_string());
    }
    let located = crate::guide::locate(Path::new("."))?;
    println!("{}", crate::guide::update(&located)?);
    Ok(ExitCode::SUCCESS)
}
