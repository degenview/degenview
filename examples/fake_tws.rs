//! A fake Trader Workstation to try Interactive Brokers charts without an account:
//!
//! ```text
//! cargo run --example fake_tws -- [port] [--delayed] [--refuse-data] [--silent] [--pacing=SECONDS] [--now=UNIX_SECONDS] [--start=UNIX_SECONDS]
//! ```
//!
//! Listens on every interface (so a virtual machine can reach it) on `port` (default 7497) and
//! serves AAPL, MSFT, SPY and BRK B with made-up prices. Point Settings ▸ Market Data ▸ Interactive Brokers at
//! the address it prints. Prices are invented: this proves the connection and the charts work,
//! nothing about Interactive Brokers' data. See `docs/interactive-brokers.md`.

#[path = "../src/service/wiring/gateway/fake_tws.rs"]
mod fake_tws;

use std::time::Duration;

fn main() {
    let mut port = 7497u16;
    let mut delayed = false;
    let mut refuse = false;
    let mut silent = false;
    let mut pacing = None;
    let mut now = 0i64;
    let mut start = 0i64;
    for argument in std::env::args().skip(1) {
        if argument == "--delayed" {
            delayed = true;
        } else if argument == "--silent" {
            silent = true;
        } else if argument == "--refuse-data" {
            refuse = true;
        } else if let Some(seconds) = argument.strip_prefix("--pacing=") {
            pacing = seconds.parse::<u64>().ok().map(Duration::from_secs);
        } else if let Some(secs) = argument.strip_prefix("--now=") {
            now = secs.parse().unwrap_or(0);
        } else if let Some(secs) = argument.strip_prefix("--start=") {
            // The clock begins here and runs on, for watching a session go by.
            start = secs.parse().unwrap_or(0);
        } else if let Ok(number) = argument.parse() {
            port = number;
        } else {
            eprintln!("unknown argument {argument}");
            std::process::exit(2);
        }
    }
    let fake = match fake_tws::FakeTws::start(&format!("0.0.0.0:{port}")) {
        Ok(fake) => fake,
        Err(error) => {
            eprintln!("cannot listen on port {port}: {error}");
            std::process::exit(1);
        }
    };
    {
        let mut options = fake.options();
        options.delayed_only = delayed;
        options.refuse_market_data = refuse;
        options.silent_updates = silent;
        options.pacing_gap = pacing;
    }
    fake.set_now(if start > 0 { start } else { now });
    let began = std::time::Instant::now();
    println!("fake Trader Workstation listening on port {}", fake.port());
    let mut shown = 0;
    loop {
        std::thread::sleep(Duration::from_millis(400));
        if start > 0 {
            fake.set_now(start + began.elapsed().as_secs() as i64);
        }
        let requests = fake.requests();
        for request in &requests[shown..] {
            println!("{:<18} {}", request.kind, request.detail);
        }
        shown = requests.len();
    }
}
