//! `kervan-docs`: builds and previews the documentation website.
//!
//! ```text
//! cargo run -p kervan-docs                      build website/dist
//! cargo run -p kervan-docs -- serve [--port N]  build, then serve it on http://127.0.0.1:4000
//! ```

use std::process::ExitCode;

use kervan_docs::{Paths, build};

const USAGE: &str = "usage:
  kervan-docs [build]
  kervan-docs serve [--port <port>]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let port = match args.as_slice() {
        [] | ["build"] => None,
        ["serve"] => Some(4000),
        ["serve", "--port", port] => match port.parse::<u16>() {
            Ok(port) => Some(port),
            Err(_) => return usage(),
        },
        _ => return usage(),
    };

    let paths = Paths::of_this_repository();
    let base_path = match build(&paths) {
        Ok(report) => {
            println!(
                "docs: built {} pages ({} files) into {}",
                report.pages,
                report.files,
                paths.display(&paths.dist).display()
            );
            report.base_path
        }
        Err(errors) => {
            eprint!("{errors}");
            return ExitCode::FAILURE;
        }
    };

    let Some(port) = port else { return ExitCode::SUCCESS };
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("error: cannot start the async runtime: {e}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(kervan_docs::serve::serve(&paths.dist, &base_path, port)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: cannot serve the docs: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::FAILURE
}
