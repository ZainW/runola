//! Asking things in a terminal: questions with defaults, yes or no, a choice, and keys typed
//! without being shown.

use std::io::{BufRead, IsTerminal, Write};

use anyhow::{Context, Result, bail};

/// Whether someone is there to answer: stdin and stderr are both a terminal.
pub fn interactive() -> bool {
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

fn read_line() -> Result<String> {
    let mut line = String::new();
    if std::io::stdin().lock().read_line(&mut line).context("reading your answer")? == 0 {
        bail!("no answer: the input ended");
    }
    Ok(line.trim().to_string())
}

/// Asks a question; an empty answer takes `default`.
pub fn ask(question: &str, default: &str) -> Result<String> {
    if default.is_empty() {
        eprint!("{question}: ");
    } else {
        eprint!("{question} [{default}]: ");
    }
    std::io::stderr().flush().ok();
    let answer = read_line()?;
    Ok(if answer.is_empty() { default.to_string() } else { answer })
}

pub fn confirm(question: &str, default: bool) -> Result<bool> {
    loop {
        eprint!("{question} [{}] ", if default { "Y/n" } else { "y/N" });
        std::io::stderr().flush().ok();
        match read_line()?.to_lowercase().as_str() {
            "" => return Ok(default),
            "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            _ => eprintln!("Answer y or n."),
        }
    }
}

/// Offers numbered options, each with a line about it. Returns the index picked.
pub fn choose(question: &str, options: &[(&str, &str)], default: usize) -> Result<usize> {
    eprintln!("{question}");
    let width = options.iter().map(|(name, _)| name.chars().count()).max().unwrap_or(0);
    for (i, (name, about)) in options.iter().enumerate() {
        eprintln!("  {}{}  {name:width$}  {about}", if i == default { ">" } else { " " }, i + 1);
    }
    loop {
        let answer = ask("Pick one", &(default + 1).to_string())?;
        match answer.parse::<usize>() {
            Ok(n) if (1..=options.len()).contains(&n) => return Ok(n - 1),
            _ => eprintln!("Type a number from 1 to {}.", options.len()),
        }
    }
}

/// Reads a secret without showing it. From a pipe it reads one line, so keys can be passed
/// through stdin and never appear in an argument, where `ps` and shell history would see them.
pub fn secret(prompt: &str) -> Result<String> {
    if !std::io::stdin().is_terminal() {
        let mut line = String::new();
        std::io::stdin().lock().read_line(&mut line).context("reading from stdin")?;
        return Ok(line.trim().to_string());
    }
    eprint!("{prompt}: ");
    std::io::stderr().flush().ok();
    let _quiet = Quiet::new();
    let answer = read_line();
    eprintln!();
    answer
}

/// Turns the terminal's echo off until dropped.
struct Quiet(Option<libc::termios>);

impl Quiet {
    fn new() -> Quiet {
        // SAFETY: termios is plain data, and tcgetattr fills it in for a terminal on fd 0.
        unsafe {
            let mut saved: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut saved) != 0 {
                return Quiet(None);
            }
            let mut quiet = saved;
            quiet.c_lflag &= !libc::ECHO;
            quiet.c_lflag |= libc::ECHONL;
            if libc::tcsetattr(0, libc::TCSANOW, &quiet) != 0 {
                return Quiet(None);
            }
            Quiet(Some(saved))
        }
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        if let Some(saved) = &self.0 {
            // SAFETY: restoring the settings read from the same terminal.
            unsafe {
                libc::tcsetattr(0, libc::TCSANOW, saved);
            }
        }
    }
}

/// A level from 0 to 1 as a bar: -48 dB to 0 dB across it.
pub fn meter(level: f32) -> String {
    const WIDTH: usize = 12;
    let db = 20.0 * level.max(1e-6).log10();
    let filled = (((db + 48.0) / 48.0).clamp(0.0, 1.0) * WIDTH as f32).round() as usize;
    format!("[{}{}]", "#".repeat(filled), " ".repeat(WIDTH - filled))
}

/// Quotes a word for a POSIX shell, so a title with quotes or `$` in it pastes as one argument.
pub fn shell_quote(word: &str) -> String {
    if !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@".contains(c)) {
        return word.to_string();
    }
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// A path with the home folder written as `~`.
pub fn tilde(path: &std::path::Path) -> String {
    match dirs::home_dir().and_then(|home| path.strip_prefix(home).ok().map(|rest| rest.to_path_buf())) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_quoted_only_when_they_need_it() {
        assert_eq!(shell_quote("s1"), "s1");
        assert_eq!(shell_quote("2026-11-10 09.00 Standup"), "'2026-11-10 09.00 Standup'");
        assert_eq!(shell_quote("it's $5"), r"'it'\''s $5'");
        assert_eq!(shell_quote(""), "''");
    }

    #[test]
    fn the_meter_fills_with_loudness() {
        assert_eq!(meter(1.0), "[############]");
        assert_eq!(meter(0.0), "[            ]");
    }
}
