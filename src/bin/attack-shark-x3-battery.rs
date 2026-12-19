//! Background service exposing Attack Shark X3 / X3 Max wireless battery to UPower / KDE Plasma via UHID.

use anyhow::{bail, Result};
use attack_shark_x3::battery_daemon::{
    BatteryMonitor, BatteryMonitorConfig, StepAction, SystemBatteryBackend,
};
use std::time::{Duration, Instant};
use tracing::info;

fn parse_args() -> Result<BatteryMonitorConfig> {
    let mut cfg = BatteryMonitorConfig::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!(
                    "attack-shark-x3-battery v{}\n\
                     Expose Attack Shark X3 / X3 Max 2.4G wireless battery level to UPower / KDE Plasma via /dev/uhid.\n\n\
                     USAGE:\n\
                       attack-shark-x3-battery [OPTIONS]\n\n\
                     OPTIONS:\n\
                       --stale-timeout-secs <N>  Remove virtual battery after N seconds without reports (default: 180, 0 = disable)\n\
                       -h, --help                Show this help\n\
                       -V, --version             Show version",
                    env!("CARGO_PKG_VERSION")
                );
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("attack-shark-x3-battery {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--stale-timeout-secs" => {
                let val = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--stale-timeout-secs requires a value"))?;
                let secs: u64 = val
                    .parse()
                    .map_err(|_| anyhow::anyhow!("Invalid integer for --stale-timeout-secs: {val}"))?;
                cfg.stale_timeout = Duration::from_secs(secs);
            }
            other => bail!("Unknown argument: {other} (try --help)"),
        }
    }
    Ok(cfg)
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let cfg = parse_args()?;
    info!(
        "Starting Attack Shark X3 battery service v{} (stale_timeout={}s)",
        env!("CARGO_PKG_VERSION"),
        cfg.stale_timeout.as_secs()
    );

    let mut monitor = BatteryMonitor::new(Box::new(SystemBatteryBackend::default()), cfg);
    loop {
        if let StepAction::Sleep(dur) = monitor.step(Instant::now()) {
            std::thread::sleep(dur);
        }
    }
}
