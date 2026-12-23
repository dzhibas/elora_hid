mod keyboard;
mod language;

use std::{
    error::Error,
    path::Path,
    sync::mpsc::{channel, Sender},
    thread,
    time::Duration,
};

use chrono::{Datelike, Duration as ChronoDuration, Timelike, Utc, Weekday};
use dotenv::dotenv;
use keyboard::Update;
use tokio::fs;
use tokio::process::Command;

/// How often to refetch new data when market is open (2 minutes)
const REFRESH_RATE_MARKET_OPEN_SECS: u64 = 2 * 60;
/// How often to refetch new data when market is closed (3 hours)
const REFRESH_RATE_MARKET_CLOSED_SECS: u64 = 3 * 60 * 60;

/// US market open time in UTC (14:30 UTC = 15:30 CET / 3:30 PM CET)
const MARKET_OPEN_HOUR: u32 = 14;
const MARKET_OPEN_MINUTE: u32 = 30;
/// US market close time in UTC (21:00 UTC = 22:00 CET / 10:00 PM CET)
const MARKET_CLOSE_HOUR: u32 = 21;
const MARKET_CLOSE_MINUTE: u32 = 0;

/// File paths and Commands
const PRICES_FILE_PATH: &str = "prices.txt";
const PULL_COMMAND: &str = "npx";
const PULL_ARGS: [&str; 2] = ["tsx", "pull.ts"];

// custom app error
type AppError = Box<dyn Error>;

/// Checks if the US stock market is currently open
/// Market hours: 14:30-21:00 UTC (15:30-22:00 CET), Monday-Friday
fn is_market_open() -> bool {
    let now = Utc::now();
    let weekday = now.weekday();

    // Market is closed on weekends
    if weekday == Weekday::Sat || weekday == Weekday::Sun {
        return false;
    }

    let current_minutes = now.hour() * 60 + now.minute();
    let open_minutes = MARKET_OPEN_HOUR * 60 + MARKET_OPEN_MINUTE;
    let close_minutes = MARKET_CLOSE_HOUR * 60 + MARKET_CLOSE_MINUTE;

    current_minutes >= open_minutes && current_minutes < close_minutes
}

/// Calculates the next market open time in UTC
fn get_next_market_open() -> chrono::DateTime<Utc> {
    let mut date = Utc::now().date_naive();
    let mut weekday = date.weekday();

    // If Saturday or Sunday, advance to Monday
    if weekday == Weekday::Sat {
        date += ChronoDuration::days(2);
    } else if weekday == Weekday::Sun {
        date += ChronoDuration::days(1);
    }

    // Now date is Monday to Friday
    let now = Utc::now();
    let open_today = date
        .and_hms_opt(MARKET_OPEN_HOUR, MARKET_OPEN_MINUTE, 0)
        .unwrap()
        .and_utc();

    if now < open_today {
        open_today
    } else {
        // After today's open, so next is tomorrow
        date += ChronoDuration::days(1);
        weekday = date.weekday();
        if weekday == Weekday::Sat {
            date += ChronoDuration::days(2);
        } else if weekday == Weekday::Sun {
            date += ChronoDuration::days(1);
        }
        date.and_hms_opt(MARKET_OPEN_HOUR, MARKET_OPEN_MINUTE, 0)
            .unwrap()
            .and_utc()
    }
}

/// Returns the appropriate refresh rate based on market hours
fn get_refresh_rate() -> Duration {
    if is_market_open() {
        log::debug!(
            "Market is open, using {} second refresh rate",
            REFRESH_RATE_MARKET_OPEN_SECS
        );
        Duration::from_secs(REFRESH_RATE_MARKET_OPEN_SECS)
    } else {
        let next_open = get_next_market_open();
        let until_open = next_open.signed_duration_since(Utc::now());
        if until_open < ChronoDuration::hours(3) {
            let delay = (until_open + ChronoDuration::minutes(2)).to_std().unwrap();
            log::info!(
                "Market closed, time until open < 3 hours, delaying {} seconds",
                delay.as_secs()
            );
            delay
        } else {
            log::info!(
                "Market is closed, using {} second refresh rate",
                REFRESH_RATE_MARKET_CLOSED_SECS
            );
            Duration::from_secs(REFRESH_RATE_MARKET_CLOSED_SECS)
        }
    }
}

/// Runs the local command to pull prices and reads the resulting file
async fn fetch_prices_from_local_command() -> Result<String, AppError> {
    log::info!(
        "Executing local command: {} {}",
        PULL_COMMAND,
        PULL_ARGS.join(" ")
    );

    // 1. Run the command
    // Note: On Windows you might need "npx.cmd" depending on your environment,
    // but usually "npx" works in modern shells.
    let status = Command::new(PULL_COMMAND)
        .args(PULL_ARGS)
        .status()
        .await
        .map_err(|e| format!("Failed to execute command: {}", e))?;

    if !status.success() {
        return Err(format!("Command finished with non-zero exit code: {}", status).into());
    }

    // 2. Check if file exists
    if !Path::new(PRICES_FILE_PATH).exists() {
        return Err(format!("Command finished, but {} was not found", PRICES_FILE_PATH).into());
    }

    // 3. Read the file content
    log::info!("Reading content from {}", PRICES_FILE_PATH);
    let content = fs::read_to_string(PRICES_FILE_PATH)
        .await
        .map_err(|e| format!("Failed to read file: {}", e))?;

    // Trim whitespace to avoid accidental newlines taking up buffer space
    let trimmed = content.trim().to_string();

    if trimmed.is_empty() {
        return Err("Price file was empty".into());
    }

    Ok(trimmed)
}

/// Turns lines of `NAME:PRICE:CHANGE` into screen lines:
/// name on the left, price and change lined up on the right
fn format_prices(content: &str) -> Vec<String> {
    content
        .lines()
        .filter(|line| !line.trim().is_empty())
        .take(keyboard::PRICE_LINES)
        .map(|line| {
            let mut parts = line.split(':').map(str::trim);
            let name = parts.next().unwrap_or("");
            let price = parts.next().unwrap_or("");
            let change = parts.next().unwrap_or("");
            format!("{:<6.6}{:>7}{:>8}", name, price, change)
        })
        .collect()
}

/// Fetches prices and hands them over to the keyboard thread
async fn run(updates: &Sender<Update>) -> Result<(), AppError> {
    let content = fetch_prices_from_local_command().await?;
    updates.send(Update::Prices(format_prices(&content)))?;
    Ok(())
}

/// Keeps fetching prices, more often while the market is open
async fn price_loop(updates: Sender<Update>) {
    loop {
        if let Err(e) = run(&updates).await {
            log::error!("Run failed (will retry next cycle): {}", e);
        }
        tokio::time::sleep(get_refresh_rate()).await;
    }
}

fn main() {
    dotenv().ok();
    env_logger::init();

    println!(
        r"
 _____ _                    _   _ ___ ____  
| ____| | ___  _ __ __ _   | | | |_ _|  _ \ 
|  _| | |/ _ \| '__/ _` |  | |_| || || | | |
| |___| | (_) | | | (_| |  |  _  || || |_| |
|_____|_|\___/|_|  \__,_|  |_| |_|___|____/ 
"
    );

    let (updates, receiver) = channel();
    thread::spawn(move || keyboard::run(receiver));

    let price_updates = updates.clone();
    thread::spawn(move || {
        tokio::runtime::Runtime::new()
            .expect("Failed to start tokio")
            .block_on(price_loop(price_updates))
    });

    // macOS only reports language changes on the main thread, so this one stays here
    language::watch(move |code| {
        if updates.send(Update::Language(code)).is_err() {
            log::error!("Keyboard thread has stopped");
        }
    });
}

#[test]
fn testing_format_prices() {
    let lines = format_prices("VWRL:170.22:+0.62%\nTSLA:392.16:-12.16%\nBTCUSD:123456:+0.27%\n");
    assert_eq!(
        lines,
        [
            "VWRL   170.22  +0.62%",
            "TSLA   392.16 -12.16%",
            "BTCUSD 123456  +0.27%",
        ]
    );
    assert!(lines.iter().all(|l| l.len() == keyboard::SCREEN_COLS));
}

#[test]
fn testing_format_prices_without_change() {
    assert_eq!(format_prices("TSLA: n/a"), ["TSLA      n/a        "]);
}
