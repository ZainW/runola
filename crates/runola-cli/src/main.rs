//! `runola-cli`, the old name for `runola <command>`. It goes away in the next release.

use std::io::IsTerminal;

fn main() -> std::process::ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    // A word for people at a terminal; never for an assistant reading the MCP stream.
    let first = args.first().and_then(|a| a.to_str()).unwrap_or_default();
    if std::io::stderr().is_terminal() && first != "mcp" {
        eprintln!(
            "runola-cli is now `runola` (as in `runola {}`); this name goes away in the next release.",
            if first.is_empty() { "status" } else { first }
        );
    }
    if args.is_empty() {
        return runola_cli::run(vec!["status".into()]);
    }
    runola_cli::run(args)
}
