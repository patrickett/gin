//! `ginlsp`: LSP over stdio, or a one-shot query when given a command.

use std::io::{BufReader, stdin, stdout};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // The checker recurses over bodies; give the server a deep stack.
    if args.is_empty() {
        let code = interpreter::with_big_stack(|| {
            let input = BufReader::new(stdin().lock());
            ginlsp::server::serve(input, stdout().lock())
        });
        return ExitCode::from(u8::try_from(code).unwrap_or(1));
    }
    match interpreter::with_big_stack(move || ginlsp::query::run(&args)) {
        Ok(answer) => {
            println!("{answer}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
