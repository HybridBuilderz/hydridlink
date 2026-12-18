# Hybrid Host — single-PC video prototype

The gaming PC runs capture, H.264 encoding, and stream output. Playback can be tested on the same desktop. This milestone sends **video only to loopback**; it does not offer remote access, audio or input forwarding.

## Run on the gaming PC

Use a fresh PowerShell after installing FFmpeg. The tested package is `winget install -e --id Gyan.FFmpeg -v 8.0.1 --scope user`. Both `ffmpeg` and `ffplay` must be on PATH, or set `HYBRID_FFMPEG` and `HYBRID_FFPLAY` to their executable paths. On the GTX 1070 with driver 582.78, builds requiring NVENC API 13.1 fail; 8.0.1 works.

```powershell
cargo +stable-gnu build --release --locked
.\target\release\hybrid-host.exe stream
# In a second terminal on the same PC:
.\target\release\hybrid-host.exe view
```

Close the viewer with `q` and stop capture with Ctrl+C. Move the viewer off the captured monitor to avoid a mirror effect. `stream --seconds 10` exits on its own. Both commands default to UDP port 5500; use `--port` on both to change it.

## Capture and verification

- The host targets native resolution, 60 fps and 20 Mbps. Use `--fps` and `--mbps` for controlled comparisons. A target frame rate is not a measurement.
- `--capture dxgi --output 0` keeps raw frames on the GPU: FFmpeg `ddagrab` feeds D3D11 textures directly to `h264_nvenc`. The default (`auto`) allows five seconds for the first encoded frame. For output 0 only, startup failure retries with primary-monitor GDI capture, which copies pixels through main memory. Both paths require working NVENC. To select that fallback directly, use `--capture primary-gdi`.
- `hybrid-host.exe benchmark` encodes five seconds to a null sink; it measures the host without viewer or network overhead. Compare the same game scene with capture disabled and enabled to measure the effect on gameplay.
- `cargo +stable-gnu test --locked` runs CLI tests. After building release, `.\scripts\test-loopback.ps1` captures the desktop, sends a bounded stream to a temporary loopback port, decodes 30 frames, and checks both processes exit. It does not write video to disk.
- `cargo +stable-gnu test --locked --all-features` also builds the original OpenH264 software baseline and verifies an encode/decode round trip. This optional build needs MinGW C++ and NASM on PATH (tested with WinGet package `BrechtSanders.WinLibs.POSIX.MSVCRT`).
