use std::path::Path;
use std::process::ExitCode;

use super::{generated, report};
use crate::codegen::HEADER;

/// `kervan schema check`: exit 1 when `<out>` differs from what `pull` would write. For CI.
/// It also warns (without failing) when `LLM.md` is an old full copy of another version's guide.
pub async fn check(args: &[&str]) -> Result<ExitCode, String> {
    if let Some(warning) = crate::guide::stale_warning(Path::new(".")) {
        eprintln!("warning: {warning}");
    }
    let (config, files, problems) = generated(args).await?;
    let mut drift = problems;
    for (name, content) in &files {
        match std::fs::read_to_string(config.out.join(name)) {
            Ok(existing) if existing == *content => {}
            Ok(_) => drift.push(format!("{name} is out of date")),
            Err(_) => drift.push(format!("{name} is missing")),
        }
    }
    for existing in generated_files(&config.out)? {
        if !files.iter().any(|(name, _)| *name == existing) {
            drift.push(format!("{existing} belongs to a table that no longer exists"));
        }
    }
    if drift.is_empty() {
        println!("schema is up to date ({} tables)", files.len().saturating_sub(1));
        Ok(ExitCode::SUCCESS)
    } else {
        eprintln!(
            "{}\nfix: run `kervan schema pull`",
            report("the generated schema does not match the database", &drift)
        );
        Ok(ExitCode::FAILURE)
    }
}

/// Names of the files in `dir` that start with the generated header.
pub(crate) fn generated_files(dir: &Path) -> Result<Vec<String>, String> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(Vec::new()) };
    let mut names = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "rs")
            && std::fs::read_to_string(&path).is_ok_and(|text| text.starts_with(HEADER))
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    Ok(names)
}
