use clap::Parser;
use ginc::cli::{Args, Cli, Command};
use ginc::compile::GinCompiler;
use std::process::ExitCode;

#[cfg(feature = "profile-allocations")]
#[global_allocator]
static ALLOCATOR: compiler_profile::TrackingAllocator<std::alloc::System> =
    compiler_profile::TrackingAllocator(std::alloc::System);

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Some(Command::Explain { code }) = cli.command {
        return explain(code.as_deref());
    }
    let mut args = cli.args.unwrap_or_default();
    let Some(path) = std::env::var_os("GIN_PROFILE_JSON") else {
        return compile(&mut args);
    };
    let (result, report) = compiler_profile::capture(|| compile(&mut args));
    let write = serde_json::to_vec_pretty(&report)
        .map_err(std::io::Error::other)
        .and_then(|bytes| std::fs::write(&path, bytes));
    if let Err(error) = write {
        eprintln!("could not write compiler profile: {error}");
        return ExitCode::FAILURE;
    }
    result
}

fn explain(code: Option<&str>) -> ExitCode {
    match ginc::explain::explain(code) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(text) => {
            eprint!("{text}");
            ExitCode::FAILURE
        }
    }
}

fn compile(args: &mut Args) -> ExitCode {
    if GinCompiler::compile_cli(args).is_success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
