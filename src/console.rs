//! Console diagnostics: lists paired Bluetooth devices, their battery and the method that worked.
//! Pass --stats to also print this process's CPU time and peak memory.

use perbluetage::battery::{Outcome, Reading};
use perbluetage::devices::{self, Device};
use perbluetage::{dongles, gatt, nintendo, winprop};
use std::sync::mpsc;
use std::time::{Duration, Instant};

type Method = (&'static str, fn(&Device) -> Outcome);

/// In order of preference. The first one that works gives the battery line.
const METHODS: [Method; 3] = [
    ("BLE Battery Service", gatt::read),
    ("Nintendo HID", nintendo::read),
    ("Windows property", winprop::read),
];

const TIMEOUT: Duration = Duration::from_secs(15);

fn main() {
    let start = Instant::now();
    let devices = match devices::list() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Could not list Bluetooth devices: {e}");
            std::process::exit(1);
        }
    };
    if devices.is_empty() {
        println!("No paired Bluetooth devices found.");
    }

    // One thread per device, so a slow device does not delay the others.
    let (tx, rx) = mpsc::channel();
    for (i, device) in devices.iter().enumerate() {
        let (tx, device) = (tx.clone(), device.clone());
        std::thread::spawn(move || {
            for (m, (_, read)) in METHODS.iter().enumerate() {
                let _ = tx.send((i, m, read(&device)));
            }
        });
    }
    drop(tx);
    let mut results: Vec<[Option<Outcome>; METHODS.len()]> = vec![Default::default(); devices.len()];
    let deadline = Instant::now() + TIMEOUT;
    while let Ok((i, m, outcome)) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        results[i][m] = Some(outcome);
    }

    for (device, outcomes) in devices.iter().zip(&results) {
        print_device(device, outcomes);
    }
    for d in dongles::list(&[]) {
        println!("{}  [USB dongle]", d.name);
        match &d.outcome {
            Ok(r) => println!("  Battery: {}  (via {})", join(r), d.method),
            Err(e) if d.off => println!("  Not connected: {e}  (via {})", d.method),
            Err(e) => println!("  Battery: could not be read: {e}  (via {})", d.method),
        }
        println!();
    }
    if std::env::args().any(|a| a == "--stats") {
        print_stats(start.elapsed());
    }
}

fn join(readings: &[Reading]) -> String {
    readings.iter().map(|r| r.to_string()).collect::<Vec<_>>().join(" / ")
}

fn print_device(device: &Device, outcomes: &[Option<Outcome>]) {
    let kind = match (device.classic, device.le) {
        (true, true) => "Classic + BLE",
        (true, false) => "Classic",
        _ => "BLE",
    };
    let state = if device.connected() { "connected" } else { "disconnected" };
    let name = if device.name.is_empty() { "(unnamed device)" } else { &device.name };
    println!("{name}  [{kind}, {state}]");

    let show = |o: &Outcome| match o {
        Ok(r) => join(r),
        Err(e) => e.clone(),
    };
    let best = METHODS.iter().zip(outcomes).find_map(|((name, _), o)| match o {
        Some(o @ Ok(_)) => Some((name, o)),
        _ => None,
    });
    match best {
        Some((method, o)) => println!("  Battery: {}  (via {method})", show(o)),
        None => println!("  Battery: could not be read"),
    }
    for ((method, _), o) in METHODS.iter().zip(outcomes) {
        let text = o.as_ref().map_or("timed out".into(), show);
        println!("    {method:<20} {text}");
    }
    println!();
}

fn print_stats(elapsed: Duration) {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let ms = |t: FILETIME| (((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64) as f64 / 10_000.0;
    let (mut c, mut e, mut k, mut u) = Default::default();
    let mut mem = PROCESS_MEMORY_COUNTERS::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let ok = unsafe {
        let p = GetCurrentProcess();
        GetProcessTimes(p, &mut c, &mut e, &mut k, &mut u).is_ok() && K32GetProcessMemoryInfo(p, &mut mem, size).as_bool()
    };
    if !ok {
        println!("Stats: could not be read");
        return;
    }
    let mb = |b: usize| b as f64 / 1048576.0;
    println!(
        "Stats: {} ms elapsed, {:.0} ms CPU, {:.1} MB peak working set, {:.1} MB peak private memory",
        elapsed.as_millis(), ms(k) + ms(u), mb(mem.PeakWorkingSetSize), mb(mem.PeakPagefileUsage)
    );
}
