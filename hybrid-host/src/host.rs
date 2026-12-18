//! Single-PC streaming host. FFmpeg owns the D3D11 surfaces from DXGI to NVENC.
use std::{
    env,
    ffi::OsString,
    io::{BufRead, BufReader},
    process::{Command, ExitCode, ExitStatus, Stdio},
    sync::mpsc,
    time::Duration,
};

const HELP: &str =
    "hybrid-host [stream|view|benchmark] [--capture auto|dxgi|primary-gdi] [--fps 60] [--mbps 20] [--output 0] [--port 5500] [--seconds N]\n\
stream: send the selected desktop at native resolution to loopback UDP (default)\n\
view: open a local ffplay window (press q to close)\n\
benchmark: encode 5 seconds of desktop to a null sink and print FFmpeg timings\n\
Use HYBRID_FFMPEG and HYBRID_FFPLAY to select the executable paths.";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Stream,
    View,
    Benchmark,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Capture {
    Auto,
    Dxgi,
    PrimaryGdi,
}

#[derive(Debug)]
struct Config {
    mode: Mode,
    fps: u32,
    mbps: u32,
    output: u32,
    port: u32,
    capture: Capture,
    seconds: u32,
}

impl Config {
    fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, String> {
        let mut args = args.into_iter().peekable();
        let mut cfg = Self {
            mode: Mode::Stream,
            fps: 60,
            mbps: 20,
            output: 0,
            port: 5500,
            capture: Capture::Auto,
            seconds: 0,
        };
        if args.peek().is_some_and(|a| !a.starts_with('-')) {
            cfg.mode = match args.next().unwrap().as_str() {
                "view" => Mode::View,
                "stream" => Mode::Stream,
                "benchmark" => Mode::Benchmark,
                other => return Err(format!("unknown mode {other}")),
            };
        }
        while let Some(flag) = args.next() {
            if flag == "--capture" && cfg.mode != Mode::View {
                cfg.capture = match args.next().as_deref() {
                    Some("auto") => Capture::Auto,
                    Some("dxgi") => Capture::Dxgi,
                    Some("primary-gdi") => Capture::PrimaryGdi,
                    _ => return Err("--capture expects auto, dxgi or primary-gdi".into()),
                };
                continue;
            }
            let (slot, range) = match flag.as_str() {
                "--port" => (&mut cfg.port, 1..=65535),
                "--seconds" if cfg.mode == Mode::Stream => (&mut cfg.seconds, 1..=86400),
                "--fps" if cfg.mode != Mode::View => (&mut cfg.fps, 1..=120),
                "--mbps" if cfg.mode != Mode::View => (&mut cfg.mbps, 1..=100),
                "--output" if cfg.mode != Mode::View => (&mut cfg.output, 0..=31),
                _ => return Err(format!("unsupported option: {flag}")),
            };
            *slot = args
                .next()
                .and_then(|s| s.parse().ok())
                .filter(|n| range.contains(n))
                .ok_or_else(|| format!("{flag} expects an integer in {range:?}"))?;
        }
        if cfg.capture == Capture::PrimaryGdi && cfg.output != 0 {
            return Err("primary-gdi supports only the primary monitor; omit --output".into());
        }
        Ok(cfg)
    }

    fn command(&self) -> (OsString, Vec<String>) {
        let url = format!("udp://127.0.0.1:{}", self.port);
        if self.mode == Mode::View {
            let url = format!("{url}?localaddr=127.0.0.1");
            let args = [
                "-hide_banner",
                "-window_title",
                "Hybrid Host",
                "-x",
                "960",
                "-y",
                "540",
                "-flags",
                "low_delay",
                "-probesize",
                "32768",
                "-analyzeduration",
                "0",
                "-f",
                "mpegts",
                &url,
            ];
            return (
                env::var_os("HYBRID_FFPLAY").unwrap_or_else(|| "ffplay".into()),
                args.map(String::from).into(),
            );
        }
        let source = format!("ddagrab=output_idx={}:framerate={}", self.output, self.fps);
        let rate = format!("{}M", self.mbps);
        let gop = self.fps.to_string();
        let mut args = [
            "-hide_banner",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            &source,
            "-an",
            "-c:v",
            "h264_nvenc",
            "-preset",
            "p3",
            "-tune",
            "ull",
            "-rc",
            "cbr",
            "-b:v",
            &rate,
            "-bf",
            "0",
            "-rc-lookahead",
            "0",
            "-zerolatency",
            "1",
            "-g",
            &gop,
        ]
        .map(String::from)
        .to_vec();
        if self.mode == Mode::Benchmark {
            args.extend(["-benchmark", "-t", "5", "-f", "null", "-"].map(String::from));
        } else {
            if self.seconds > 0 {
                args.extend(["-t".into(), self.seconds.to_string()]);
            }
            args.extend(
                ["-muxdelay", "0", "-flush_packets", "1", "-f", "mpegts"].map(String::from),
            );
            args.push(format!("{url}?pkt_size=1316"));
        }
        (
            env::var_os("HYBRID_FFMPEG").unwrap_or_else(|| "ffmpeg".into()),
            args,
        )
    }
}

// The primary monitor starts at desktop coordinates (0, 0) even if another
// monitor extends the virtual desktop into negative coordinates.
#[cfg(windows)]
fn primary_size() -> String {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetSystemMetrics(index: i32) -> i32;
        fn SetProcessDPIAware() -> i32;
    }
    unsafe {
        SetProcessDPIAware();
        format!("{}x{}", GetSystemMetrics(0), GetSystemMetrics(1))
    }
}

fn run(cfg: &Config) -> Result<ExitStatus, String> {
    let (exe, args) = cfg.command();
    let launch = |args: &[String]| {
        Command::new(&exe)
            .args(args)
            .status()
            .map_err(|e| format!("cannot start {exe:?}: {e}"))
    };
    if cfg.mode == Mode::View {
        return launch(&args);
    }
    if cfg.capture != Capture::PrimaryGdi {
        let mut child = Command::new(&exe)
            .args(["-progress", "pipe:1"])
            .args(&args)
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start {exe:?}: {e}"))?;
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(1);
        let reader = std::thread::spawn(move || {
            let mut first = Some(tx);
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if line
                    .strip_prefix("frame=")
                    .and_then(|n| n.trim().parse::<u64>().ok())
                    .is_some_and(|n| n > 0)
                {
                    if let Some(tx) = first.take() {
                        let _ = tx.send(());
                    }
                }
            }
        });
        let ready = rx.recv_timeout(Duration::from_secs(5)).is_ok();
        if !ready {
            let _ = child.kill();
        }
        let result = child.wait().map_err(|e| e.to_string());
        let _ = reader.join();
        if ready {
            return result;
        }
        if cfg.capture != Capture::Auto || cfg.output != 0 {
            return Err("no encoded frame from DXGI within 5 seconds; check display state and FFmpeg diagnostics".into());
        }
        eprintln!("No encoded DXGI frame; retrying primary monitor with GDI capture. Encoding still uses NVENC.");
    }
    #[cfg(windows)]
    {
        let size = primary_size();
        let fps = cfg.fps.to_string();
        let mut gdi = [
            "-hide_banner",
            "-nostdin",
            "-f",
            "gdigrab",
            "-framerate",
            &fps,
            "-video_size",
            &size,
            "-offset_x",
            "0",
            "-offset_y",
            "0",
            "-i",
            "desktop",
        ]
        .map(String::from)
        .to_vec();
        let encoder = args
            .iter()
            .position(|a| a == "-an")
            .expect("capture arguments include encoder");
        gdi.extend_from_slice(&args[encoder..]);
        launch(&gdi)
    }
    #[cfg(not(windows))]
    {
        Err("desktop capture requires Windows".into())
    }
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let cfg = match Config::parse(args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}\n{HELP}");
            return ExitCode::from(2);
        }
    };
    match run(&cfg) {
        Ok(s) if s.success() => ExitCode::SUCCESS,
        Ok(s) => {
            eprintln!("media process exited with {s}");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("{e}\n{HELP}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(args: &str) -> Result<Config, String> {
        Config::parse(args.split_whitespace().map(String::from))
    }
    #[test]
    fn stream_keeps_gpu_frames_and_uses_loopback() {
        let (_, args) = parse("").unwrap().command();
        assert!(args.contains(&"ddagrab=output_idx=0:framerate=60".into()));
        assert!(args.contains(&"h264_nvenc".into()));
        assert_eq!(args.last().unwrap(), "udp://127.0.0.1:5500?pkt_size=1316");
    }
    #[test]
    fn rejects_bad_inputs() {
        for s in [
            "wat",
            "--output -1",
            "--port 65536",
            "--fps 0",
            "--mbps",
            "view --fps 60",
            "--host 0.0.0.0",
            "--capture primary-gdi --output 1",
        ] {
            assert!(parse(s).is_err(), "{s}");
        }
    }
    #[test]
    fn benchmark_encodes_without_network() {
        let (_, args) = parse("benchmark --fps 30 --output 1 --mbps 8")
            .unwrap()
            .command();
        assert!(args.contains(&"ddagrab=output_idx=1:framerate=30".into()));
        assert!(args.contains(&"8M".into()));
        assert!(args.ends_with(&["-t", "5", "-f", "null", "-"].map(String::from)));
    }
    #[test]
    fn viewer_receives_on_selected_port() {
        let (_, args) = parse("view --port 5501").unwrap().command();
        assert_eq!(
            args.last().unwrap(),
            "udp://127.0.0.1:5501?localaddr=127.0.0.1"
        );
    }
}
