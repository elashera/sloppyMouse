pub mod config;
pub mod hidpp;
pub mod inventory;
pub mod logitech;

pub mod keyboard;

pub mod bootstrap;
pub mod peer;

pub mod agent;
pub mod agent_config;
mod agent_recovery;
pub mod follow;

#[cfg(unix)]
pub mod pairing;
#[cfg(not(unix))]
pub mod pairing {
    /// Persistent pairing is currently supported only by the native macOS app.
    pub fn run_ui(_: &std::path::Path) -> anyhow::Result<()> {
        let message = "Pairing UI is unavailable on this platform.";
        println!(
            "{}",
            serde_json::json!({"state":"failed", "message":message})
        );
        anyhow::bail!("{message}")
    }
}

pub mod setup;
