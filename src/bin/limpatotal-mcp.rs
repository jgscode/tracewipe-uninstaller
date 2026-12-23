use limpatotal::{mcp::Server, sys};
use std::io::{BufRead, Write};

fn main() -> Result<(), String> {
    let allow = std::env::args().any(|a| a == "--permitir-alteracoes");
    let mut server = Server::new(allow, sys::data_dir()?);
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = server.handle(&line) {
            writeln!(out, "{reply}").and_then(|_| out.flush()).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}
