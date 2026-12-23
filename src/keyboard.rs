//! Talks to the screen on the Elora keyboard over raw HID.
//!
//! Packets are 32 bytes, zero padded. The other side is `raw_hid_receive_kb`
//! in vial-qmk/keyboards/splitkb/elora/rev1/rev1.c:
//!   F0 01 'L' 'T'             input language
//!   F0 02 <line 0-2> <text>   one price line, up to 21 characters

use std::{
    ffi::CString,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::Duration,
};

use hidapi::{DeviceInfo, HidApi};

use crate::AppError;

/// splitkb.com vendor id
const VENDOR_ID: u16 = 0x8D1D;
/// Elora product id
const PRODUCT_ID: u16 = 0x9D9D;

const USAGE_ID: u16 = 0x61;
const USAGE_PAGE: u16 = 0xFF60;

/// HID packet size in bytes
const PACKET_SIZE: usize = 32;
const PACKET_MARK: u8 = 0xF0;
const PACKET_LANGUAGE: u8 = 0x01;
const PACKET_PRICE: u8 = 0x02;

/// What fits on the screen
pub const SCREEN_COLS: usize = 21;
pub const PRICE_LINES: usize = 3;

/// How often to look whether the keyboard was plugged in again
const RECONNECT_CHECK: Duration = Duration::from_secs(2);

type Packet = [u8; PACKET_SIZE];

/// Something new to show
pub enum Update {
    Language(String),
    Prices(Vec<String>),
}

/// Sends updates to the keyboard as they arrive, and everything again after a reconnect.
/// Runs until the sending side is gone.
pub fn run(updates: Receiver<Update>) {
    let mut language: Option<Packet> = None;
    let mut prices: Vec<Packet> = Vec::new();
    // Keyboard that already shows the latest state, None when something is still to be sent
    let mut up_to_date: Option<CString> = None;
    let mut api: Option<HidApi> = None;

    loop {
        match updates.recv_timeout(RECONNECT_CHECK) {
            Ok(Update::Language(code)) => {
                log::info!("Input language: {}", code);
                language = Some(language_packet(&code));
                up_to_date = None;
            }
            Ok(Update::Prices(lines)) => {
                prices = price_packets(&lines);
                up_to_date = None;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }

        let packets: Vec<&Packet> = language.iter().chain(prices.iter()).collect();
        if packets.is_empty() {
            continue;
        }
        match sync(&mut api, &packets, up_to_date.as_ref()) {
            Ok(path) => up_to_date = path,
            Err(e) => {
                log::debug!("Could not send to keyboard, will retry: {}", e);
                up_to_date = None;
            }
        }
    }
}

/// Sends the packets unless this very connection already has them.
/// Returns the connected keyboard, or None when there is none.
fn sync(
    api: &mut Option<HidApi>,
    packets: &[&Packet],
    up_to_date: Option<&CString>,
) -> Result<Option<CString>, AppError> {
    match api {
        Some(api) => api.refresh_devices()?,
        None => *api = Some(HidApi::new()?),
    }
    let api = api.as_ref().unwrap();

    let Some(info) = find_elora_device(api) else {
        return Ok(None);
    };
    // macOS gives a new path each time the keyboard is plugged in
    let path = info.path().to_owned();
    if up_to_date == Some(&path) {
        return Ok(Some(path));
    }

    let device = info.open_device(api)?;
    for packet in packets {
        // hidapi wants the report id first, 0 when the device doesn't use any
        let mut report = [0; PACKET_SIZE + 1];
        report[1..].copy_from_slice(&packet[..]);
        device.write(&report)?;
    }
    log::info!("Sent {} packets to keyboard", packets.len());
    Ok(Some(path))
}

/// searches for connected elora keyboard
fn find_elora_device(api: &HidApi) -> Option<&DeviceInfo> {
    api.device_list().find(|&dev| {
        dev.vendor_id() == VENDOR_ID
            && dev.product_id() == PRODUCT_ID
            && dev.usage() == USAGE_ID
            && dev.usage_page() == USAGE_PAGE
    })
}

fn packet(header: &[u8], text: &str, max: usize) -> Packet {
    let mut buf = [0; PACKET_SIZE];
    buf[..header.len()].copy_from_slice(header);
    for (slot, byte) in buf[header.len()..].iter_mut().zip(text.bytes().take(max)) {
        *slot = byte;
    }
    buf
}

fn language_packet(code: &str) -> Packet {
    packet(&[PACKET_MARK, PACKET_LANGUAGE], code, 2)
}

/// Always covers every line, so an old price never stays behind
fn price_packets(lines: &[String]) -> Vec<Packet> {
    (0..PRICE_LINES)
        .map(|i| {
            let text = lines.get(i).map(String::as_str).unwrap_or("");
            packet(&[PACKET_MARK, PACKET_PRICE, i as u8], text, SCREEN_COLS)
        })
        .collect()
}

#[test]
fn testing_language_packet() {
    let buf = language_packet("LT");
    assert_eq!(&buf[..5], &[0xF0, 0x01, b'L', b'T', 0]);
}

#[test]
fn testing_price_packets() {
    let lines = vec!["TSLA".to_string(), "x".repeat(40)];
    let packets = price_packets(&lines);
    assert_eq!(packets.len(), PRICE_LINES);
    assert_eq!(&packets[0][..8], b"\xF0\x02\x00TSLA\0");
    // too long text is cut at the screen edge
    assert_eq!(packets[1][3 + SCREEN_COLS - 1], b'x');
    assert_eq!(packets[1][3 + SCREEN_COLS], 0);
    // missing line is cleared
    assert_eq!(&packets[2][..4], &[0xF0, 0x02, 0x02, 0]);
}
