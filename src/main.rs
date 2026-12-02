use anyhow::{Context, Result, bail, ensure};
use clap::{Parser, Subcommand};
use hidapi::HidApi;
use serde_json::json;
use sloppymouse::{agent, agent_config, bootstrap, config::Config, inventory, keyboard, logitech};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Parser)]
#[command(
    version,
    about = "Hardware diagnostics and experimental authenticated follow-on-connection (no typing required). No input forwarding."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// One bounded local device setup operation from NDJSON stdin; never switches hardware.
    SetupUi {
        /// Absolute private managed setup directory; existing bindings are never overwritten.
        #[arg(long)]
        store: PathBuf,
    },
    /// One bounded local pairing UI operation from NDJSON stdin; never switches hardware.
    PairUi {
        /// Absolute private managed profile directory; credentials are never command arguments.
        #[arg(long)]
        store: PathBuf,
    },
    /// Generate a NEW random pairing key file; never print or overwrite the secret.
    PairKey {
        #[arg(long)]
        output: PathBuf,
    },
    /// Create a NEW explicit two-host agent configuration; no network or hardware access.
    AgentInit {
        #[arg(long)]
        binding: PathBuf,
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        peer_host: String,
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=3))]
        local_channel: u8,
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=3))]
        peer_channel: u8,
        #[arg(long)]
        listen: std::net::SocketAddr,
        #[arg(long)]
        peer: std::net::SocketAddr,
        #[arg(long)]
        output: PathBuf,
    },
    /// Run experimental follow-on-connection (no typing required; no keyboard opening on macOS). Ordinary connections settle for 500 ms; default dry-run never switches hardware.
    Agent {
        #[arg(long)]
        config: PathBuf,
        /// Menu-bar saved pair: follow while the owning stdin pipe stays open and refresh the peer address on redial.
        #[arg(long, conflicts_with = "seconds")]
        saved_pair_session: bool,
        /// Minutes between searches after six unsuccessful saved-pair attempts.
        #[arg(long, requires = "saved_pair_session", value_parser = clap::value_parser!(u64).range(1..=60))]
        retry_minutes: Option<u64>,
        /// Allow one guarded mouse switch per fresh authorized request.
        #[arg(long)]
        execute: bool,
        #[arg(long, default_value_t = 3600, value_parser = clap::value_parser!(u64).range(1..=43200))]
        seconds: u64,
    },
    /// Create a NEW local Bluetooth binding from explicitly selected devices; no switching.
    BindBluetooth {
        #[arg(long)]
        keyboard_path: String,
        #[arg(long)]
        mouse_path: String,
        #[arg(long)]
        host: String,
        #[arg(long, default_value = "escritorio")]
        group: String,
        /// Parent directory must exist. Existing files are never overwritten.
        #[arg(long)]
        output: PathBuf,
    },
    /// Mouse-only test on a confirmed paired channel; no keyboard-profile guess.
    SwitchChannel {
        #[arg(long)]
        config: PathBuf,
        /// Expected current channel; checked live before any switch.
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=3))]
        from: u8,
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=3))]
        channel: u8,
        /// Sends one ChangeHost write; default is read-only dry-run.
        #[arg(long)]
        execute: bool,
    },
    /// Observe only the bound Bluetooth Keychron; never log keys or trigger a switch.
    Observe {
        #[arg(long)]
        config: PathBuf,
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=3600))]
        seconds: u64,
    },
    /// Enumerate HID interfaces, not paired-device records or proof of activity.
    Enumerate {
        #[arg(long)]
        all: bool,
    },
    /// Read-only HID++ capability/identity queries on one explicitly selected path.
    Probe {
        #[arg(long)]
        path: String,
        /// 255: direct Bluetooth/USB; 1..6: explicitly selected receiver slot.
        #[arg(long, default_value_t = 255)]
        device_index: u8,
        /// 17 (long, default) or 16 (short). Never a fixed feature index.
        #[arg(long, default_value_t = 17)]
        report_id: u8,
    },
    /// Validate a local binding file without opening hardware.
    CheckConfig {
        #[arg(long)]
        config: PathBuf,
    },
    /// Plan a configured mouse switch. Only --execute sends one ChangeHost write.
    Switch {
        #[arg(long)]
        config: PathBuf,
        #[arg(long)]
        to: String,
        /// May disconnect this mouse immediately. Use only an already-paired channel.
        #[arg(long)]
        execute: bool,
    },
    /// Observe destination control after initial absence, independently of send success.
    WatchMouse {
        #[arg(long)]
        config: PathBuf,
        /// Expected local mouse channel; cannot contradict a configured mapping.
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=3))]
        channel: Option<u8>,
        #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u64).range(1..=3600))]
        seconds: u64,
    },
}

fn output(value: impl serde::Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}
fn main() {
    let command = Cli::parse().command;
    let setup_ui = matches!(&command, Command::SetupUi { .. });
    if let Err(error) = run(command) {
        if !setup_ui {
            eprintln!("error: {error:#}");
        }
        std::process::exit(1);
    }
}
fn run(command: Command) -> Result<()> {
    match command {
        Command::SetupUi { store } => sloppymouse::setup::run_ui(&store),
        Command::PairUi { store } => sloppymouse::pairing::run_ui(&store),
        Command::PairKey { output: path } => {
            agent_config::create_key(&path)?;
            output(
                json!({"state":"pair_key_created","secret_printed":false,"next":"transfer this file securely to the explicitly paired host; never commit it"}),
            )
        }
        Command::AgentInit {
            binding,
            key,
            peer_host,
            local_channel,
            peer_channel,
            listen,
            peer,
            output: path,
        } => {
            let binding_path = std::fs::canonicalize(binding)?;
            agent_config::read_key(&key)?;
            let key = std::fs::canonicalize(key)?;
            let binding = Config::load(&binding_path)?;
            let c = agent_config::AgentConfig {
                version: 1,
                binding: binding_path,
                key,
                peer_host,
                local_channel,
                peer_channel,
                listen,
                peer,
            };
            c.validate_binding(&binding)?;
            agent_config::save_private_new(&path, &serde_json::to_vec_pretty(&c)?)?;
            output(
                json!({"state":"agent_config_created","network_contacted":false,"hardware_checked":false}),
            )
        }
        Command::Agent {
            config,
            saved_pair_session,
            retry_minutes,
            execute,
            seconds,
        } => {
            if saved_pair_session {
                #[cfg(unix)]
                return agent::run_saved_pair_with_interval(
                    execute,
                    &config,
                    retry_minutes.unwrap_or(30),
                );
                #[cfg(not(unix))]
                {
                    let _ = retry_minutes;
                    anyhow::bail!("saved pair sessions require macOS");
                }
            } else {
                let (c, binding) = agent_config::AgentConfig::load(&config)?;
                agent::run(&c, &binding, execute, seconds)
            }
        }
        Command::BindBluetooth {
            keyboard_path,
            mouse_path,
            host,
            group,
            output: path,
        } => {
            ensure!(
                !path.try_exists()?,
                "output already exists; choose a new local file"
            );
            let api = HidApi::new()?;
            let devices = inventory::enumerate(&api, true);
            let (keyboard, mouse) =
                bootstrap::select_devices(&devices, &keyboard_path, &mouse_path)?;
            let caps = logitech::probe(&mut logitech::open(&api, mouse, 255, 17)?)?;
            let config = bootstrap::make_config(&group, &host, keyboard, mouse, &caps)?;
            bootstrap::save_new(&config, &path)?;
            output(
                json!({"state":"local_binding_created", "host":host, "mouse_channel":caps.current_channel,
                "keyboard_profiles_configured":false, "switch_sent":false,
                "path_bound":config.keyboard.selector.path.is_some() || config.mouse.selector.path.is_some()}),
            )
        }
        Command::SwitchChannel {
            config,
            from,
            channel,
            execute,
        } => {
            ensure!(
                from != channel,
                "source and target must be distinct channels"
            );
            let c = Config::load(&config)?;
            let api = HidApi::new()?;
            let device = inventory::select(&api, &c.mouse.selector)?;
            let mut client =
                logitech::open(&api, &device, c.mouse.device_index, c.mouse.report_id)?;
            let caps = logitech::probe(&mut client)?;
            let feature = logitech::authorize_from(&caps, &c.mouse, from, channel)?;
            let start = Instant::now();
            if execute && let Err(error) = client.switch_once(feature, channel - 1) {
                output(
                    json!({"state":"attempt_outcome_unknown", "arrival_confirmed":false, "automatic_retry":false}),
                )?;
                return Err(error.context("switch outcome unknown; check both hosts and use manual recovery; do not blindly retry"));
            }
            output(
                json!({"state":if execute {"command_written_arrival_unconfirmed"} else {"dry_run_no_switch"},
                "group":c.group,"source_channel":from,"mouse_channel":channel,"resolved_feature_index":feature,
                "command_write_ms":if execute {Some(start.elapsed().as_millis())} else {None},
                "arrival_confirmed":false,"automatic_retry":false}),
            )
        }
        Command::Observe { config, seconds } => {
            keyboard::observe(&Config::load(&config)?.keyboard, seconds)
        }
        Command::Enumerate { all } => output(
            json!({"state":"enumerated_only", "devices": inventory::enumerate(&HidApi::new()?, all)}),
        ),
        Command::Probe {
            path,
            device_index,
            report_id,
        } => {
            let api = HidApi::new()?;
            let matches: Vec<_> = inventory::enumerate(&api, true)
                .into_iter()
                .filter(|d| d.path == path)
                .collect();
            let device = matches
                .first()
                .context("path is not currently enumerated; enumerate again")?;
            // macOS can expose several usage pairs for one OS path; all share one device.
            ensure!(
                matches.iter().all(|d| d.vendor_id == device.vendor_id
                    && d.product_id == device.product_id
                    && d.serial == device.serial),
                "ambiguous path identity"
            );
            let start = Instant::now();
            let caps =
                logitech::probe(&mut logitech::open(&api, device, device_index, report_id)?)?;
            output(
                json!({"state":"control_reachable", "interface":device, "capabilities":caps, "probe_ms":start.elapsed().as_millis(), "switch_tested":false}),
            )
        }
        Command::CheckConfig { config } => {
            let c = Config::load(&config)?;
            output(
                json!({"valid":true, "group":c.group, "host":c.local_host, "hardware_checked":false}),
            )
        }
        Command::Switch {
            config,
            to,
            execute,
        } => {
            let c = Config::load(&config)?;
            let target = c.destination(&to)?;
            let api = HidApi::new()?;
            let device = inventory::select(&api, &c.mouse.selector)?;
            let mut client =
                logitech::open(&api, &device, c.mouse.device_index, c.mouse.report_id)?;
            let caps = logitech::probe(&mut client)?;
            let feature = logitech::authorize(&caps, &c.mouse, target.mouse_channel)?;
            let start = Instant::now();
            if execute && let Err(error) = client.switch_once(feature, target.mouse_channel - 1) {
                output(
                    json!({"state":"attempt_outcome_unknown", "arrival_confirmed":false, "automatic_retry":false}),
                )?;
                return Err(error.context("switch write failed; check both hosts and use manual recovery; do not blindly retry"));
            }
            output(json!({
                "state": if execute {"command_written_arrival_unconfirmed"} else {"dry_run_no_switch"},
                "group":c.group, "destination":to, "mouse_channel":target.mouse_channel,
                "keyboard_profile":target.keyboard_profile, "resolved_feature_index":feature,
                "command_write_ms":if execute {Some(start.elapsed().as_millis())} else {None},
                "arrival_confirmed":false, "automatic_retry":false
            }))
        }
        Command::WatchMouse {
            config,
            channel,
            seconds,
        } => {
            let c = Config::load(&config)?;
            let configured = c.destinations.get(&c.local_host).map(|d| d.mouse_channel);
            if let (Some(requested), Some(expected)) = (channel, configured) {
                ensure!(
                    requested == expected,
                    "explicit channel conflicts with configured local channel"
                );
            }
            let local_channel = channel.or(configured).context("provide --channel or configure this host's own mouse channel under destinations before observing arrival")?;
            let start = Instant::now();
            let mut api = HidApi::new()?;
            let mut baseline = true;
            loop {
                api.refresh_devices()?;
                let observed = inventory::select(&api, &c.mouse.selector).and_then(|d| {
                    let mut client =
                        logitech::open(&api, &d, c.mouse.device_index, c.mouse.report_id)?;
                    logitech::probe(&mut client)
                });
                if let Ok(caps) = observed {
                    ensure!(
                        caps.device_kind == 3
                            && caps.unit_id.eq_ignore_ascii_case(&c.mouse.expected_unit_id),
                        "mouse identity mismatch at destination"
                    );
                    ensure!(
                        caps.current_channel == Some(local_channel),
                        "mouse is not on the configured local channel"
                    );
                    if baseline {
                        bail!(
                            "mouse already controllable at startup; baseline is not a new arrival"
                        )
                    }
                    return output(
                        json!({"state":"local_control_verified_after_unavailability", "logical_mouse":c.mouse.logical_id, "channel":local_channel, "elapsed_ms":start.elapsed().as_millis(), "request_correlated":false}),
                    );
                }
                if baseline {
                    eprintln!(
                        "Baseline: control unavailable. This is not proof of physical absence; waiting for verified local control."
                    );
                }
                baseline = false;
                if start.elapsed() >= Duration::from_secs(seconds) {
                    bail!("arrival not confirmed before deadline")
                }
                std::thread::sleep(Duration::from_millis(300));
            }
        }
    }
}
