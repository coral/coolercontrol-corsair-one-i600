//! Sends CPU/GPU temperatures to the cooling controller every 500 ms.
//!
//! Report format (HID output report 0x20, 64 data bytes):
//!     0x20 0x03  CPU CPU CPU  GPU GPU GPU  0...   (whole degrees Celsius)
//!
//! Fail-safe: a temperature that cannot be read is reported as FAILSAFE_C, so the
//! controller speeds the fans up rather than down. If this process stops, the
//! controller returns to full speed on its own.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

const VID: u32 = 0x1B1C;
const PID: u32 = 0x0D27;
const INTERVAL: Duration = Duration::from_millis(500);
const FAILSAFE_C: u8 = 90;
const MAX_C: f64 = 110.0;
const REPORT_LEN: usize = 64;
const GPU_STALE: Duration = Duration::from_secs(5);
const O_NONBLOCK: i32 = 0o4000;

#[derive(Default, Clone)]
pub struct Snapshot {
    pub device_path: Option<String>,
    pub serial: Option<String>,
    pub sent_cpu: Option<u8>,
    pub sent_gpu: Option<u8>,
}

#[derive(Default)]
pub struct Shared {
    state: Mutex<Snapshot>,
    gpu: Mutex<Option<(f64, Instant)>>,
}

impl Shared {
    pub fn snapshot(&self) -> Snapshot {
        self.state.lock().unwrap().clone()
    }
    fn gpu(&self) -> Option<f64> {
        let g = *self.gpu.lock().unwrap();
        g.filter(|(_, at)| at.elapsed() < GPU_STALE).map(|(t, _)| t)
    }
    fn set_gpu(&self, t: f64) {
        *self.gpu.lock().unwrap() = Some((t, Instant::now()));
    }
    /// The values being sent, or, before the first send, what would be sent now.
    /// Always returns both, so CoolerControl never sees an empty status.
    pub fn reported_temps(&self) -> (u8, u8) {
        let snap = self.snapshot();
        let cpu = snap.sent_cpu.unwrap_or_else(|| {
            to_byte(hwmon_temp_path(CPU_CHIPS).as_deref().and_then(read_millideg))
        });
        let gpu = snap.sent_gpu.unwrap_or_else(|| to_byte(self.gpu()));
        (cpu, gpu)
    }
}

const CPU_CHIPS: &[&str] = &["coretemp", "k10temp", "zenpower"];

/// Whether the controller is plugged in, whether or not it has been opened yet.
pub fn controller_present() -> bool {
    find_hidraw().is_some()
}

pub fn spawn(shared: std::sync::Arc<Shared>) {
    let s = shared.clone();
    thread::spawn(move || gpu_reader(&s));
    thread::spawn(move || feed_loop(&shared));
}

fn read_trim(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

/// The hidraw node of the controller and its serial number, if present.
fn find_hidraw() -> Option<(PathBuf, Option<String>)> {
    let want = format!(":{VID:08X}:{PID:08X}");
    for entry in fs::read_dir("/sys/class/hidraw").ok()?.flatten() {
        let uevent = fs::read_to_string(entry.path().join("device/uevent")).unwrap_or_default();
        let matches = uevent
            .lines()
            .any(|l| l.starts_with("HID_ID=") && l.to_uppercase().ends_with(&want));
        if matches {
            let serial = uevent
                .lines()
                .find_map(|l| l.strip_prefix("HID_UNIQ="))
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            return Some((Path::new("/dev").join(entry.file_name()), serial));
        }
    }
    None
}

/// First hwmon temp1_input whose chip name is in `names`, in order of preference.
fn hwmon_temp_path(names: &[&str]) -> Option<PathBuf> {
    let chips: Vec<(String, PathBuf)> = fs::read_dir("/sys/class/hwmon")
        .ok()?
        .flatten()
        .filter_map(|e| Some((read_trim(&e.path().join("name"))?, e.path())))
        .collect();
    names.iter().find_map(|want| {
        chips
            .iter()
            .find(|(n, _)| n == want)
            .map(|(_, p)| p.join("temp1_input"))
    })
}

fn read_millideg(p: &Path) -> Option<f64> {
    read_trim(p)?.parse::<f64>().ok().map(|v| v / 1000.0)
}

/// Keeps the latest GPU temperature: nvidia-smi for the proprietary driver,
/// otherwise a hwmon sensor (nouveau, amdgpu).
fn gpu_reader(shared: &Shared) {
    loop {
        let child = Command::new("nvidia-smi")
            .args([
                "--query-gpu=temperature.gpu",
                "--format=csv,noheader,nounits",
                "-lms",
                "1000",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut child) = child {
            if let Some(out) = child.stdout.take() {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Ok(t) = line.split(',').next().unwrap_or("").trim().parse::<f64>() {
                        shared.set_gpu(t);
                    }
                }
            }
            let _ = child.wait();
        }
        // nvidia-smi missing or exited: fall back to hwmon for a while, then retry it.
        if let Some(p) = hwmon_temp_path(&["nouveau", "amdgpu", "nova"]) {
            for _ in 0..30 {
                if let Some(t) = read_millideg(&p) {
                    shared.set_gpu(t);
                }
                thread::sleep(Duration::from_secs(1));
            }
        } else {
            thread::sleep(Duration::from_secs(5));
        }
    }
}

fn to_byte(t: Option<f64>) -> u8 {
    match t {
        Some(t) if t.is_finite() => t.clamp(0.0, MAX_C) as u8,
        _ => FAILSAFE_C,
    }
}

fn open_device(path: &Path) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_NONBLOCK)
        .open(path)
}

fn feed_loop(shared: &Shared) {
    let mut dev: Option<File> = None;
    let mut cpu_path: Option<PathBuf> = None;
    let mut last_log = Instant::now() - Duration::from_secs(3600);
    let mut warned_missing = false;
    thread::sleep(Duration::from_millis(1500)); // let the first GPU reading arrive
    loop {
        if dev.is_none() {
            match find_hidraw() {
                Some((path, serial)) => match open_device(&path) {
                    Ok(f) => {
                        eprintln!("opened cooling controller at {}", path.display());
                        let mut st = shared.state.lock().unwrap();
                        st.device_path = Some(path.display().to_string());
                        st.serial = serial;
                        dev = Some(f);
                        warned_missing = false;
                    }
                    Err(e) => {
                        eprintln!("cannot open {}: {e} (the plugin must run as root)", path.display());
                        thread::sleep(Duration::from_secs(5));
                        continue;
                    }
                },
                None => {
                    if !warned_missing {
                        eprintln!("cooling controller 1b1c:0d27 not found; retrying");
                        warned_missing = true;
                    }
                    shared.state.lock().unwrap().device_path = None;
                    thread::sleep(Duration::from_secs(5));
                    continue;
                }
            }
        }
        if cpu_path.is_none() {
            cpu_path = hwmon_temp_path(CPU_CHIPS);
            if cpu_path.is_none() {
                eprintln!("no CPU temperature sensor found; reporting {FAILSAFE_C}C");
            }
        }
        let cpu = to_byte(cpu_path.as_deref().and_then(read_millideg));
        let gpu = to_byte(shared.gpu());

        let mut pkt = [0u8; REPORT_LEN + 1];
        pkt[..8].copy_from_slice(&[0x20, 0x03, cpu, cpu, cpu, gpu, gpu, gpu]);
        let f = dev.as_mut().unwrap();
        match f.write_all(&pkt) {
            Ok(()) => {
                // Drain any replies so the kernel buffer never fills up.
                let mut buf = [0u8; 128];
                while let Ok(n) = f.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                }
                {
                    let mut st = shared.state.lock().unwrap();
                    st.sent_cpu = Some(cpu);
                    st.sent_gpu = Some(gpu);
                }
                if last_log.elapsed() > Duration::from_secs(300) {
                    eprintln!("feeding controller: cpu={cpu}C gpu={gpu}C");
                    last_log = Instant::now();
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {}
            Err(e) => {
                eprintln!("write to controller failed: {e}; reconnecting");
                dev = None;
                let mut st = shared.state.lock().unwrap();
                st.device_path = None;
                st.sent_cpu = None;
                st.sent_gpu = None;
                drop(st);
                thread::sleep(Duration::from_secs(2));
                continue;
            }
        }
        thread::sleep(INTERVAL);
    }
}
