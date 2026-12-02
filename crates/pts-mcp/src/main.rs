use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use pts_mcp::{McpRegistryConfig, McpServer, WindowsSkillExecutor};

fn print_help() {
    eprintln!(
        "pts-mcp {} — PTS (Products to Skills) Model Context Protocol Server (stdio)\n\n\
         USAGE:\n  \
           pts-mcp [--skills-dir <path>]\n\n\
         OPTIONS:\n  \
           --skills-dir <path>  Explicit directory containing PTS skill folders\n  \
           --version            Print version and exit\n  \
           -h, --help           Show this help message\n\n\
         Add to Claude Desktop / Cursor / Antigravity MCP config:\n  \
           {{\n    \
             \"mcpServers\": {{\n      \
               \"pts\": {{ \"command\": \"pts-mcp.exe\", \"args\": [] }}\n    \
             }}\n  \
           }}",
        env!("CARGO_PKG_VERSION")
    );
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let mut skills_dir: Option<PathBuf> = None;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("pts-mcp {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--skills-dir" => {
                let Some(val) = args.next() else {
                    eprintln!("[pts-mcp] error: --skills-dir requires a path argument");
                    return ExitCode::FAILURE;
                };
                if !val.trim().is_empty() {
                    skills_dir = Some(PathBuf::from(val));
                }
            }
            other => {
                eprintln!("[pts-mcp] warning: ignoring unknown argument '{other}'");
            }
        }
    }

    let cfg = McpRegistryConfig::from_cli(skills_dir);
    let server = McpServer::new(cfg, WindowsSkillExecutor);
    if let Err(e) = server.run_stdio() {
        eprintln!("[pts-mcp] stdio transport error: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
