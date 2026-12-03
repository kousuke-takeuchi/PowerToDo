/// `powertodo-mcp hash-passphrase`: reads one line from stdin and prints its Argon2id PHC string.
fn hash_passphrase_command() -> i32 {
    let mut line = String::new();
    if let Err(e) = std::io::stdin().read_line(&mut line) {
        eprintln!("powertodo-mcp: could not read the passphrase: {e}");
        return 1;
    }
    let passphrase = line.trim_end_matches(['\r', '\n']);
    if let Err(e) = powertodo_mcp::auth::check_new_passphrase(passphrase) {
        eprintln!("powertodo-mcp: {e}");
        return 2;
    }
    match powertodo_mcp::auth::hash_passphrase(passphrase) {
        Ok(phc) => {
            println!("{phc}");
            0
        }
        Err(e) => {
            eprintln!("powertodo-mcp: {e}");
            1
        }
    }
}

#[tokio::main]
async fn main() {
    if std::env::args().nth(1).as_deref() == Some("hash-passphrase") {
        std::process::exit(hash_passphrase_command());
    }
    let config = match powertodo_mcp::config::Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("powertodo-mcp: {e}");
            std::process::exit(2);
        }
    };
    if let Err(e) = powertodo_mcp::server::run(config).await {
        eprintln!("powertodo-mcp: {e}");
        std::process::exit(1);
    }
}
