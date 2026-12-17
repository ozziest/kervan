use std::path::Path;
use std::process::ExitCode;

/// `kervan new <name> [--kervan-path <path>]`: writes a project skeleton into `./<name>`.
pub fn new(args: &[&str]) -> Result<ExitCode, String> {
    let (name, kervan_path) = match args {
        [name] => (*name, None),
        [name, "--kervan-path", path] => {
            let path = Path::new(path)
                .canonicalize()
                .map_err(|e| format!("cannot find the kervan crate at {path}: {e}"))?;
            (*name, Some(path))
        }
        _ => return Err("usage: kervan new <name> [--kervan-path <path to the kervan crate>]".to_string()),
    };
    let root = crate::new::create(Path::new("."), name, kervan_path.as_deref())?;
    println!(
        "created {}\n\nnext:\n  cd {name}\n  cp .env.example .env\n  # write your tables in migrations/0001_init.sql\n  cargo run -- migrate\n  kervan schema pull\n  cargo run",
        root.display()
    );
    Ok(ExitCode::SUCCESS)
}
