//! `runola assistants`: connecting Claude Code, Cursor and the like, what they may do, and
//! what they did.

use std::collections::BTreeSet;

use anyhow::{Result, bail};
use clap::Subcommand;
use runola_core::assistants::{self as policy, Access};
use runola_core::config::Config;

use crate::clients::{self, Client, Entry};
use crate::term;

#[derive(Subcommand)]
pub enum AssistantsCommand {
    /// Connect assistants installed here (or the ones named), and turn assistants on.
    Connect {
        #[arg(value_enum)]
        clients: Vec<Client>,
        /// What they may do: read, edit, write_up, record. Read only unless you say more.
        #[arg(long)]
        access: Option<String>,
        /// Don't ask first.
        #[arg(long, short)]
        yes: bool,
        /// Change nothing; print what to paste into an assistant Runola doesn't know.
        #[arg(long)]
        print: bool,
    },
    /// Take Runola out of assistants it connected (all of them, unless you name some).
    Disconnect {
        #[arg(value_enum)]
        clients: Vec<Client>,
    },
    /// Say what assistants may do, or change it: `runola assistants access read,edit`.
    Access { levels: Option<String> },
    /// Let connected assistants use Runola again.
    On,
    /// Stop every assistant using Runola at once, leaving them connected.
    Off,
    /// Whether assistants are on, what they may do, and which are connected.
    Status,
    /// What assistants did lately: which tools, on which meetings. Never what was in them.
    Log {
        #[arg(long, default_value_t = 30)]
        limit: usize,
    },
}

pub fn run(command: AssistantsCommand) -> Result<()> {
    match command {
        AssistantsCommand::Connect { clients, access, yes, print } => connect(clients, access.as_deref(), yes, print),
        AssistantsCommand::Disconnect { clients } => disconnect(clients),
        AssistantsCommand::Access { levels } => access(levels.as_deref()),
        AssistantsCommand::On => switch(true),
        AssistantsCommand::Off => switch(false),
        AssistantsCommand::Status => status(),
        AssistantsCommand::Log { limit } => log(limit),
    }
}

/// Changes the settings file as written, so keys from the environment stay out of it.
fn change_settings(change: impl FnOnce(&mut Config)) -> Result<()> {
    // Read and saved under the settings lock, so a change saved elsewhere meanwhile stays.
    Config::update(|config| {
        change(config);
        Ok(())
    })
    .map(drop)
}

fn describe(access: &BTreeSet<Access>) {
    for level in Access::ALL {
        let (mark, verb) = if access.contains(&level) { ("+", "can") } else { ("-", "can't") };
        println!("  {mark} {verb} {}", level.describe());
    }
    println!("  - can't delete meetings, hear audio, see file paths or read your keys, ever");
}

fn connect(mut chosen: Vec<Client>, access: Option<&str>, yes: bool, print: bool) -> Result<()> {
    let entry = Entry::this_program(None)?;
    if print {
        println!("{}", clients::snippet(&entry));
        eprintln!("Then turn assistants on with `runola assistants on`.");
        return Ok(());
    }
    let granted = match access {
        Some(levels) => Access::parse_list(levels)?,
        None => Config::load()?.assistants.access,
    };
    if chosen.is_empty() {
        chosen = Client::ALL.into_iter().filter(|c| c.installed()).collect();
    }
    if chosen.is_empty() {
        println!(
            "No assistants Runola knows were found here. To add Runola to another one, paste this into its MCP settings:\n"
        );
        println!("{}", clients::snippet(&entry));
        return Ok(());
    }
    let names: Vec<&str> = chosen.iter().map(|c| c.name()).collect();
    println!("Found {}.\n", names.join(", "));
    let mut plans = Vec::new();
    for client in &chosen {
        match client.describe(&entry) {
            Ok(plan) => {
                println!("{:<15} {plan}", client.name());
                plans.push(*client);
            }
            Err(e) => println!("{:<15} skipped: {e:#}", client.name()),
        }
    }
    println!("\nThey will be able to:");
    describe(&granted);
    println!("Change that later with `runola assistants access`.\n");
    if plans.is_empty() {
        bail!("there is nothing Runola can connect");
    }
    if !yes {
        if !term::interactive() {
            bail!("nothing was changed: add --yes to connect without being asked");
        }
        let question =
            if plans.len() == 1 { "Connect it?".to_string() } else { format!("Connect all {}?", plans.len()) };
        if !term::confirm(&question, true)? {
            println!("Nothing was changed.");
            return Ok(());
        }
    }
    let mut done = Vec::new();
    for client in plans {
        match client.connect(&entry) {
            Ok(()) => {
                println!("Connected {}.", client.name());
                done.push(client);
            }
            Err(e) => eprintln!("Couldn't connect {}: {e:#}", client.name()),
        }
    }
    // Access is granted only once some assistant can use it.
    if !done.is_empty() {
        change_settings(|config| {
            config.assistants.enabled = true;
            config.assistants.access = granted.clone();
        })?;
    }
    if let Some(first) = done.first() {
        println!("\nRestart {} if it's open. Then {}.", first.name(), first.try_this());
        Ok(())
    } else {
        bail!("no assistant was connected")
    }
}

fn disconnect(chosen: Vec<Client>) -> Result<()> {
    let connected = clients::connected();
    let chosen = if chosen.is_empty() { connected.clone() } else { chosen };
    if chosen.is_empty() {
        println!("Runola isn't connected to any assistant.");
        return Ok(());
    }
    let mut failed = false;
    for client in &chosen {
        match client.disconnect() {
            Ok(()) => println!("Disconnected {}.", client.name()),
            Err(e) => {
                failed = true;
                eprintln!("Couldn't disconnect {}: {e:#}", client.name());
            }
        }
    }
    if clients::connected().is_empty() {
        change_settings(|config| config.assistants.enabled = false)?;
        println!("No assistant is connected now, so assistants are off.");
    }
    if failed { bail!("not every assistant was disconnected") } else { Ok(()) }
}

fn access(levels: Option<&str>) -> Result<()> {
    let Some(levels) = levels else {
        let config = Config::load()?;
        println!("Assistants are {}. They:", if config.assistants.enabled { "on" } else { "off" });
        describe(&config.assistants.access);
        println!("\nChange it with `runola assistants access read,edit` (read, edit, write_up, record).");
        return Ok(());
    };
    let granted = Access::parse_list(levels)?;
    change_settings(|config| config.assistants.access = granted.clone())?;
    println!("Assistants now:");
    describe(&granted);
    Ok(())
}

fn switch(on: bool) -> Result<()> {
    change_settings(|config| config.assistants.enabled = on)?;
    match on {
        true if clients::connected().is_empty() => {
            println!("Assistants are on, but none is connected: `runola assistants connect`.")
        }
        true => println!("Assistants are on."),
        false => println!("Assistants are off. Connected ones see only that Runola is turned off for them."),
    }
    Ok(())
}

fn status() -> Result<()> {
    let config = Config::load()?;
    let a = &config.assistants;
    println!("Assistants are {}.", if a.enabled { "on" } else { "off" });
    describe(&a.access);
    if a.max_age_days > 0 {
        println!("  Meetings older than {} days are hidden.", a.max_age_days);
    }
    let connected = clients::connected();
    println!();
    for client in Client::ALL {
        let state = match (connected.contains(&client), client.installed()) {
            (true, _) => "connected",
            (false, true) => "installed, not connected",
            (false, false) => continue,
        };
        println!("  {:<15} {state}", client.name());
    }
    if let Ok(path) = policy::log_path() {
        println!("\nWhat they did: `runola assistants log` ({})", term::tilde(&path));
    }
    Ok(())
}

fn log(limit: usize) -> Result<()> {
    let entries = policy::recent(limit)?;
    if entries.is_empty() {
        println!("No assistant has used Runola yet.");
        return Ok(());
    }
    let zone = jiff::tz::TimeZone::system();
    for entry in entries {
        let at = entry.at.to_zoned_datetime(zone.clone()).strftime("%a %-d %b %H:%M").to_string();
        let what = match entry.meetings.len() {
            0 => String::new(),
            1 => entry.meetings[0].clone(),
            n => format!("{n} meetings"),
        };
        let outcome = match (&entry.ok, &entry.error) {
            (true, Some(note)) => format!("  {note}"),
            (true, None) => String::new(),
            (false, Some(error)) => format!("  refused: {}", error.lines().next().unwrap_or_default()),
            (false, None) => "  failed".to_string(),
        };
        // What assistants sent ends up here: nothing that could steer the terminal.
        let line = format!("{at}  {:<14} {:<18} {what}{outcome}", entry.client, entry.tool);
        println!("{}", line.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>());
    }
    Ok(())
}
