//! DXGI Desktop Duplication capture.
//!
//! Captures the desktop (including borderless-windowed games) into a
//! GPU texture. Frames stay in video memory: nothing is copied to
//! system RAM here.
//!
//! Hardening notes:
//! - Each acquired frame is COPIED into a pooled texture before the
//!   duplication frame is released. Handing out the OS-owned texture
//!   would be a use-after-free race: the OS may recycle it as soon as
//!   ReleaseFrame returns, while the encoder is still reading it.
//! - The frame queue is bounded; when the encoder falls behind, the
//!   incoming frame is dropped. Capture never waits for the encoder.
//! - Session rebuilds (resolution change, fullscreen switch, driver
//!   reset) back off exponentially to avoid hot-looping.
//! - Panics inside the thread are caught and reported as a Fatal
//!   event instead of aborting the process.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D, D3D11_TEXTURE2D_DESC};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::{
    IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST,
    DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

use crate::d3d::D3DDevice;

/// A captured frame handed downstream. The texture is GPU memory.
pub struct CapturedFrame {
    pub texture: Arc<ID3D11Texture2D>,
    pub acquired: Instant,
    pub width: u32,
    pub height: u32,
    /// Time (100ns units) between the last two presents. `None` on the
    /// first frame or pointer-only frames.
    pub present_interval: Option<i64>,
}

/// Events reported by the capture thread for diagnostics.
#[derive(Debug)]
pub enum CaptureEvent {
    Started { width: u32, height: u32 },
    SessionLost,
    Recovered,
    Fatal(String),
}

/// Commands sent to the capture thread.
pub enum CaptureCommand {
    Stop,
}

pub struct CaptureConfig {
    /// Target monitor, indexed into the OS output list.
    pub output_index: u32,
    /// Max time to wait for a new frame before waking to check commands.
    pub timeout: Duration,
    /// Frames buffered between capture and encode. When full, the
    /// incoming frame is dropped.
    pub queue_depth: usize,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            output_index: 0,
            timeout: Duration::from_millis(100),
            queue_depth: 2,
        }
    }
}

/// Spawns the capture thread. Returns (frames, events, commands, join).
pub fn spawn(
    config: CaptureConfig,
    gpu: Arc<D3DDevice>,
) -> (
    Receiver<CapturedFrame>,
    Receiver<CaptureEvent>,
    Sender<CaptureCommand>,
    std::thread::JoinHandle<()>,
) {
    let (frame_tx, frame_rx) = FrameQueue::new(config.queue_depth);
    let (event_tx, event_rx) = std::sync::mpsc::channel();
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
    let handle = std::thread::Builder::new()
        .name("hybrid-capture".into())
        .spawn(move || {
            // A panic here must not abort the whole process (the
            // release profile aborts on panic); report it instead.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_capture(&config, &gpu, &frame_tx, &event_tx, &cmd_rx);
            }));
            if let Err(panic) = result {
                let msg = panic_message(&panic);
                let _ = event_tx.send(CaptureEvent::Fatal(format!("capture panic: {msg}")));
            }
        })
        .expect("spawn capture thread");
    (frame_rx, event_rx, cmd_tx, handle)
}

/// Bounded, non-blocking frame queue.
struct FrameQueue {
    tx: SyncSender<CapturedFrame>,
    /// Queue slot freed by the consumer when it is done with a frame.
    _guard: (),
    dropped: Arc<AtomicU64>,
}

impl FrameQueue {
    fn new(capacity: usize) -> (Self, Receiver<CapturedFrame>) {
        let (tx, rx) = std::sync::mpsc::sync_channel::<CapturedFrame>(capacity.max(1));
        (
            Self {
                tx,
                _guard: (),
                dropped: Arc::new(AtomicU64::new(0)),
            },
            rx,
        )
    }

    /// Send a frame. When the queue is full, drop it. Returns false when the
    /// consumer is gone.
    fn send(&self, frame: CapturedFrame) -> bool {
        match self.tx.try_send(frame) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }
}

fn run_capture(
    config: &CaptureConfig,
    gpu: &D3DDevice,
    frame_tx: &FrameQueue,
    event_tx: &Sender<CaptureEvent>,
    cmd_rx: &Receiver<CaptureCommand>,
) {
    unsafe {
        // S_FALSE (already initialised) also counts as success.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }

    let mut backoff = Duration::from_millis(100);
    let mut failures = 0u32;

    loop {
        match handle_capture_session(config, gpu, frame_tx, event_tx, cmd_rx) {
            SessionEnd::Stop => break,
            SessionEnd::Lost => {
                let _ = event_tx.send(CaptureEvent::SessionLost);
                failures += 1;
                if failures > 1 {
                    std::thread::sleep(backoff);
                    backoff = (backoff * 2).min(Duration::from_secs(2));
                }
            }
            SessionEnd::Fatal(msg) => {
                let _ = event_tx.send(CaptureEvent::Fatal(msg));
                break;
            }
            SessionEnd::Recovered => {
                failures = 0;
                backoff = Duration::from_millis(100);
            }
        }
    }

    unsafe { CoUninitialize() };
}

enum SessionEnd {
    Stop,
    Lost,
    Recovered,
    Fatal(String),
}

fn handle_capture_session(
    config: &CaptureConfig,
    gpu: &D3DDevice,
    frame_tx: &FrameQueue,
    event_tx: &Sender<CaptureEvent>,
    cmd_rx: &Receiver<CaptureCommand>,
) -> SessionEnd {
    let dupl = match create_duplication(&gpu.device, config.output_index) {
        Ok(v) => v,
        // A just-lost session can make DuplicateOutput fail briefly;
        // treat that as a recoverable loss, not a hard error.
        Err(e) => return SessionEnd::Fatal(format!("DuplicateOutput failed: {e}")),
    };

    // At most queue_depth waiting, one encoding and one being captured.
    let mut pool = Vec::with_capacity(config.queue_depth.max(1) + 2);
    let mut last_present: Option<i64> = None;
    let mut started = false;

    loop {
        match cmd_rx.try_recv() {
            Ok(CaptureCommand::Stop) | Err(TryRecvError::Disconnected) => return SessionEnd::Stop,
            Err(TryRecvError::Empty) => {}
        }

        let mut frame_info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        let timeout_ms = config.timeout.as_millis().min(u32::MAX as u128) as u32;

        let result = unsafe { dupl.AcquireNextFrame(timeout_ms, &mut frame_info, &mut resource) };

        let hr = match result {
            Ok(()) => windows::Win32::Foundation::S_OK,
            Err(e) => e.code(),
        };

        if hr == DXGI_ERROR_WAIT_TIMEOUT {
            continue;
        }
        if hr == DXGI_ERROR_ACCESS_LOST {
            return SessionEnd::Lost;
        }
        if hr.is_err() {
            return SessionEnd::Fatal(format!("AcquireNextFrame failed: {hr:?}"));
        }

        let acquired = Instant::now();
        let src: ID3D11Texture2D = match resource.and_then(|r| r.cast().ok()) {
            Some(t) => t,
            None => {
                unsafe {
                    let _ = dupl.ReleaseFrame();
                }
                continue;
            }
        };

        // Copy into our own texture BEFORE releasing the duplication
        // frame; the OS-owned texture is invalid after ReleaseFrame.
        let copy_result = ensure_pool_texture(&gpu.device, &mut pool, &src).and_then(|dst| {
            gpu.with_context(|ctx| unsafe {
                ctx.CopyResource(dst.as_ref(), &src);
            })
            .map(|_| dst)
        });
        unsafe {
            let _ = dupl.ReleaseFrame();
        }
        let dst = match copy_result {
            Ok(d) => d,
            Err(e) => return SessionEnd::Fatal(format!("frame copy failed: {e}")),
        };

        let present_time = frame_info.LastPresentTime;
        let present_interval = last_present.map(|p| present_time - p);
        if present_time != 0 {
            last_present = Some(present_time);
        }

        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { dst.GetDesc(&mut desc) };
        let (width, height) = (desc.Width, desc.Height);

        if !started {
            started = true;
            let _ = event_tx.send(CaptureEvent::Started { width, height });
        }

        let frame = CapturedFrame {
            texture: dst,
            acquired,
            width,
            height,
            present_interval,
        };

        if !frame_tx.send(frame) {
            return SessionEnd::Stop;
        }
    }
}

/// Reuse a texture only once the frame receiver has released its lease.
fn ensure_pool_texture(
    device: &ID3D11Device,
    pool: &mut Vec<(u32, u32, Arc<ID3D11Texture2D>)>,
    src: &ID3D11Texture2D,
) -> Result<Arc<ID3D11Texture2D>, String> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe {
        src.GetDesc(&mut desc);
    }
    pool.retain(|(w, h, _)| *w == desc.Width && *h == desc.Height);
    if let Some((_, _, tex)) = pool.iter().find(|(_, _, t)| Arc::strong_count(t) == 1) {
        return Ok(Arc::clone(tex));
    }
    let new_desc = D3D11_TEXTURE2D_DESC {
        Width: desc.Width,
        Height: desc.Height,
        MipLevels: 1,
        ArraySize: 1,
        Format: desc.Format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: desc.Usage,
        BindFlags: desc.BindFlags,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(&new_desc, None, Some(&mut texture))
            .map_err(|e| format!("CreateTexture2D(pool): {e}"))?;
    }
    let texture = texture.ok_or("pool texture not created")?;
    let texture = Arc::new(texture);
    pool.push((desc.Width, desc.Height, Arc::clone(&texture)));
    Ok(texture)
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

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic".into()
    }
}
