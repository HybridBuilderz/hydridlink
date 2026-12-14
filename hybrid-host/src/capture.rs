//! DXGI Desktop Duplication capture.
//!
//! Captures the desktop (including borderless-windowed games) straight
//! into a GPU texture. Frames stay in video memory: nothing is copied
//! to system RAM here. The encoder consumes the texture directly.

use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11CreateDevice,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Dxgi::{
    IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

/// A captured frame handed downstream. The texture is GPU memory.
pub struct CapturedFrame {
    pub texture: ID3D11Texture2D,
    pub acquired: Instant,
    /// Time (100ns units) between the last two presents. `None` on the
    /// first frame or pointer-only frames.
    pub present_interval: Option<i64>,
}

/// Commands sent from the main loop to the capture thread.
pub enum CaptureCommand {
    Stop,
}

pub struct CaptureConfig {
    /// Target monitor, indexed into the OS output list.
    pub output_index: u32,
    /// Max time to wait for a new frame before waking to check commands.
    pub timeout: Duration,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self { output_index: 0, timeout: Duration::from_millis(100) }
    }
}

/// Spawns the capture thread. Returns a receiver of captured GPU frames
/// and a sender for control commands.
pub fn spawn(
    config: CaptureConfig,
) -> (Receiver<CapturedFrame>, Sender<CaptureCommand>, std::thread::JoinHandle<()>) {
    let (frame_tx, frame_rx) = std::sync::mpsc::channel();
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    let handle = std::thread::Builder::new()
        .name("hybrid-capture".into())
        .spawn(move || run_capture(config, frame_tx, cmd_rx))
        .expect("spawn capture thread");
    (frame_rx, cmd_tx, handle)
}

fn run_capture(
    config: CaptureConfig,
    frame_tx: Sender<CapturedFrame>,
    cmd_rx: Receiver<CaptureCommand>,
) {
    // COM must be initialised on every thread that touches DXGI/D3D.
    unsafe {
        // S_FALSE (already initialised) also counts as success.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut access_lost_total = 0u32;
    // The OS invalidates duplication sessions on resolution changes and
    // fullscreen mode switches; rebuild the session and continue.
    while !handle_capture_session(&config, &frame_tx, &cmd_rx, &mut access_lost_total) {
        // Loop again: the session was lost, rebuild it.
    }

    unsafe { CoUninitialize() };
}

/// Runs one duplication session. Returns `true` when the caller should
/// stop (Stop command or channel closed), `false` when the session was
/// lost and must be rebuilt.
fn handle_capture_session(
    config: &CaptureConfig,
    frame_tx: &Sender<CapturedFrame>,
    cmd_rx: &Receiver<CaptureCommand>,
    access_lost_total: &mut u32,
) -> bool {
    let (device, context) = match create_d3d11_device() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[capture] fatal: cannot create D3D11 device: {e}");
            return true;
        }
    };
    let dupl = match create_duplication(&device, config.output_index) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[capture] fatal: DuplicateOutput failed: {e}");
            return true;
        }
    };

    let mut last_present: Option<i64> = None;

    loop {
        // Non-blocking command check.
        match cmd_rx.try_recv() {
            Ok(CaptureCommand::Stop) | Err(std::sync::mpsc::TryRecvError::Disconnected) => return true,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let timeout_ms = config.timeout.as_millis().min(u32::MAX as u128) as u32;

        let result = unsafe {
            dupl.AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource)
        };

        let hr = match result {
            Ok(()) => windows::Win32::Foundation::S_OK,
            Err(e) => e.code(),
        };        if hr == DXGI_ERROR_WAIT_TIMEOUT {
            continue;
        }
        if hr == DXGI_ERROR_ACCESS_LOST {
            *access_lost_total += 1;
            eprintln!(
                "[capture] access lost (session invalidated, rebuilding...)"
            );
            return false;
        }
        if hr.is_err() {
            eprintln!("[capture] AcquireNextFrame failed: {hr:?}");
            return true;
        }

        // The OS hands us the updated desktop image as a GPU texture.
        let texture: ID3D11Texture2D = match resource.and_then(|r| r.cast().ok()) {
            Some(t) => t,
            None => {
                unsafe {
                    let _ = dupl.ReleaseFrame();
                }
                continue;
            }
        };

        let present_time = frame_info.LastPresentTime;
        let present_interval = last_present.map(|p| present_time - p);
        if present_time != 0 {
            last_present = Some(present_time);
        }

        let frame = CapturedFrame {
            texture,
            acquired: Instant::now(),
            present_interval,
        };

        // Hand the frame downstream. The receiver owns the texture and
        // must call `release` before the next AcquireNextFrame, which
        // the synchronous `send` guarantees here (backpressure).
        if frame_tx.send(frame).is_err() {
            unsafe {
                let _ = dupl.ReleaseFrame();
            }
            return true;
        }
        // The receiver has processed the frame synchronously; release
        // the duplication frame now so capture can continue.
        unsafe {
            let _ = dupl.ReleaseFrame();
        }

        let _ = context;
    }
}

fn create_d3d11_device() -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    Ok((
        device.ok_or_else(|| windows::core::Error::new(
            E_FAIL, "D3D11CreateDevice returned no device"))?,
        context.ok_or_else(|| windows::core::Error::new(
            E_FAIL, "D3D11CreateDevice returned no context"))?,
    ))
}

fn create_duplication(
    device: &ID3D11Device,
    output_index: u32,
) -> windows::core::Result<IDXGIOutputDuplication> {
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    let dxgi_device: IDXGIDevice = device.cast()?;
    let adapter = unsafe { dxgi_device.GetAdapter()? };
    let output = unsafe { adapter.EnumOutputs(output_index)? };
    let output1: IDXGIOutput1 = output.cast()?;
    unsafe { output1.DuplicateOutput(device) }
}
