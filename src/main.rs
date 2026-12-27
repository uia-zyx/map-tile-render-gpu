//! Thin executable entry point; application composition lives in `server`.
mod server;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    server::run().await
}
