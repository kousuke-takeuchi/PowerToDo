#[tokio::main]
async fn main() {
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
