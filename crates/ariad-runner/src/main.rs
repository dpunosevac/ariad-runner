use std::io::{BufRead, IsTerminal, Write};
use std::process::{Command, ExitCode, Stdio};

use ariad_protocol::AgentId;
use ariad_runner::secrets::{self, Secret};

const USAGE: &str = "\
usage:
  ariad                          print version
  ariad set-token <agent>        store the agent's token (read from stdin)
  ariad set-token <agent> --remove
                                 remove it; the agent uses its own login";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        [] => {
            println!(
                "ariad {} (protocol v{})",
                env!("CARGO_PKG_VERSION"),
                ariad_protocol::PROTOCOL_VERSION
            );
            Ok(())
        }
        ["set-token", agent] => agent_arg(agent).and_then(set_token),
        ["set-token", agent, "--remove"] => agent_arg(agent).and_then(remove_token),
        ["-h" | "--help" | "help"] => {
            println!("{USAGE}");
            Ok(())
        }
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn agent_arg(name: &str) -> Result<AgentId, String> {
    name.parse().map_err(|e| format!("{e}"))
}

fn set_token(agent: AgentId) -> Result<(), String> {
    let hint = match agent {
        AgentId::Claude => " (from `claude setup-token`)",
        _ => "",
    };
    let line = read_secret_line(&format!("{agent} token{hint}: ")).map_err(|e| e.to_string())?;
    let secret = Secret::new(&line).map_err(|e| e.to_string())?;
    secrets::os_store()
        .set(agent, &secret)
        .map_err(|e| e.to_string())?;
    println!("stored; new {agent} jobs use it, no restart needed");
    Ok(())
}

fn remove_token(agent: AgentId) -> Result<(), String> {
    let removed = secrets::os_store()
        .remove(agent)
        .map_err(|e| e.to_string())?;
    if removed {
        println!("removed; {agent} jobs now use {agent}'s own login");
    } else {
        println!("no {agent} token was stored");
    }
    Ok(())
}

/// One line from stdin. On a terminal it prompts and turns echo off while
/// reading, so the token is not left on screen.
fn read_secret_line(prompt: &str) -> std::io::Result<String> {
    let stdin = std::io::stdin();
    let tty = stdin.is_terminal();
    if tty {
        eprint!("{prompt}");
        std::io::stderr().flush()?;
        stty("-echo");
    }
    let mut line = String::new();
    let read = stdin.lock().read_line(&mut line);
    if tty {
        stty("echo");
        eprintln!();
    }
    read.map(|_| line)
}

fn stty(mode: &str) {
    let _ = Command::new("stty")
        .arg(mode)
        .stdin(Stdio::inherit())
        .status();
}
