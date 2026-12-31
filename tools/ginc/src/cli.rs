use clap::{Parser, ValueEnum};
use std::path::PathBuf;

pub use backend::Profile;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum Emit {
    /// Build an executable when the selected module has an entry; otherwise check only.
    #[default]
    Auto,
    /// Produce a native executable.
    Exe,
    /// Produce one object file per module in an output directory.
    Obj,
    /// Emit MLIR text.
    Mlir,
    /// Emit the checked package interface.
    Interface,
    /// Check without emission.
    Check,
}

#[derive(Parser, Debug)]
#[command(
    version,
    about,
    args_conflicts_with_subcommands = true,
    subcommand_negates_reqs = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
    #[command(flatten)]
    pub args: Option<Args>,
}

#[derive(clap::Subcommand, Debug)]
pub enum Command {
    /// Tell what an error or a warning means, with an example and how it is put right.
    Explain {
        /// The code an error ends with, such as `missing-arm`; without one, every code is listed.
        code: Option<String>,
    },
}

#[derive(clap::Args, Debug, Default)]
pub struct Args {
    /// A package directory, module directory, or Gin source file.
    pub input: PathBuf,
    #[arg(long, value_enum, default_value = "auto")]
    pub emit: Emit,
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// Target triple; defaults to the package target or host. The program reads it as `#target`.
    #[arg(long)]
    pub target: Option<String>,
    #[arg(long, default_value = "debug")]
    pub profile: Profile,
    #[arg(long, value_enum, default_value = "human")]
    pub message_format: crate::reporting::MessageFormat,
    /// Maximum errors to display; omitted errors still cause failure.
    #[arg(long)]
    pub max_errors: Option<usize>,
    #[arg(long, value_enum, default_value = "own")]
    pub warnings: crate::reporting::WarningScope,
    /// Print per-phase timings, also enabled by GINC_TIMINGS.
    #[arg(long)]
    pub timings: bool,
    /// Write JSON timings and suppress build status.
    #[arg(long)]
    pub timings_json: Option<PathBuf>,
    /// Suppress build status, but retain diagnostics and requested timings.
    #[arg(short, long)]
    pub quiet: bool,
    /// Skip MLIR optimization and compile LLVM IR with -O0.
    #[arg(long)]
    pub fast_llvm: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reporting::MessageFormat;

    fn parsed<'a>(words: impl IntoIterator<Item = &'a str>) -> Result<Args, clap::Error> {
        Cli::try_parse_from(words).map(|cli| cli.args.unwrap())
    }

    #[test]
    fn explain_takes_a_code_and_no_package() {
        let cli = Cli::try_parse_from(["ginc", "explain", "missing-arm"]).unwrap();
        let Some(Command::Explain { code }) = cli.command else {
            panic!("{cli:?}");
        };
        assert_eq!(code.as_deref(), Some("missing-arm"));
        assert!(Cli::try_parse_from(["ginc"]).is_err());
    }

    #[test]
    fn ordinary_commands_select_the_compiler_without_a_stack_flag() {
        let args = parsed(["ginc", "package"]).unwrap();
        assert_eq!(args.emit, Emit::Auto);
        assert_eq!(args.profile, Profile::Debug);
        assert!(args.output.is_none());
    }

    #[test]
    fn all_emission_modes_accept_diagnostic_options() {
        for mode in ["auto", "exe", "obj", "mlir", "check", "interface"] {
            let args = parsed([
                "ginc",
                "package",
                "--emit",
                mode,
                "--message-format=json",
                "--max-errors=2",
                "--warnings=deps",
            ])
            .unwrap();
            assert_eq!(args.message_format, MessageFormat::Json);
            assert_eq!(args.max_errors, Some(2));
        }
    }

    #[test]
    fn a_program_is_given_no_words_of_its_own() {
        assert!(parsed(["ginc", "package", "--", "--size", "wide"]).is_err());
    }

    #[test]
    fn removed_stack_selection_flags_are_not_accepted() {
        for arguments in [
            vec!["ginc", "package", "--check-new"],
            vec!["ginc", "package", "--emit-new", "exe"],
            vec!["ginc", "package", "--legacy"],
        ] {
            assert!(parsed(arguments).is_err());
        }
    }
}
