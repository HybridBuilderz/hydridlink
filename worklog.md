# Hybrid Host worklog

## 2026-12-15 — Local video works on the gaming PC

The gaming PC now builds and runs capture, H.264 encoding, and playback without a laptop. The verified milestone is **1920×1080 desktop video over loopback**. Sustained 60 fps during gameplay is still an open target.

### Implemented

- **Hardware encoding:** the default Rust host (`hybrid-host/src/host.rs`) runs FFmpeg with GTX 1070 NVENC. It requests low-latency H.264 with no B-frames or lookahead. FFmpeg 8.0.1 works with the installed 582.78 driver; the previous FFmpeg build required a newer NVENC API.
- **Capture selection:** `auto` tries DXGI Desktop Duplication first, passing D3D11 textures directly to NVENC. If output 0 produces no encoded frame within five seconds, the host retries using GDI on the primary monitor. GDI copies pixels through system memory but still uses NVENC. Either path can be selected explicitly for comparison.
- **Local playback and measurement:** `stream` sends MPEG-TS over loopback UDP; `view` displays it with ffplay. Frame rate, bitrate, monitor, port, and stream duration are configurable. `benchmark` encodes five seconds to a null sink to measure the host without viewer overhead.
- **Software baseline:** the original OpenH264 pipeline is available behind `software-baseline`. Its texture pool now waits for the consumer to release a texture before reusing it, and staging-texture map errors reach the caller.

### Verification on the GTX 1070

| Check | Recorded result |
| --- | --- |
| Rust release build and automated tests | Release build succeeded. Four host CLI tests and one OpenH264 encode/decode round-trip test passed. |
| Live stream and playback | `scripts/test-loopback.ps1` decoded 30 live desktop frames and verified clean exit. A separate viewer run opened the playback window and closed successfully. |
| Desktop encode benchmark | 249 frames in 5.002 s at 1920×1080 (about 50 fps), using **GDI + NVENC** with a 60 fps target. This run had no game or viewer load. |
| GPU-only capture | DXGI opened the monitor but delivered no frames in the tested session. The successful playback and benchmark runs used the fallback. |

See [README.md](README.md) for the commands to reproduce these checks.

## Roadmap

1. **Verify GPU-only capture and gameplay performance.** Diagnose the missing first DXGI frame on this PC. Decode a live stream with `--capture dxgi`, then repeat the same game scene with capture off and on. Record game frame times, encoded fps, drops, latency, and CPU/GPU use before setting a supported streaming profile.
2. **Make the local session playable.** Add game audio and keyboard, mouse, and controller input. Verify audio/video sync and measure input-to-display latency during play.
3. **Validate remote streaming.** Test one client over USB-tethered 5G. Measure loaded latency, jitter, loss, data use, and reconnect behavior. Determine whether carrier NAT requires a public relay; the laptop is no longer part of the architecture.
4. **Ship customer clients.** Build the Windows client first, then Android with touch and controller support. The current ffplay viewer is the local test client.
5. **Meter playing time.** Implement one-time, device-bound keys, server-authoritative balances, session heartbeats, and a usage ledger. The host must stop play when the balance expires.
6. **Restrict access to approved games.** Use a restricted Windows account and controlled launcher. Test game exit, crash, and disconnect: none should expose the owner's desktop or files.
7. **Adapt to network conditions.** Use measured latency, jitter, loss, and throughput to adjust bitrate, frame rate, or resolution. Show actual session diagnostics in the client.
8. **Add private administration.** Give the owner a way to issue and revoke keys and inspect sessions and usage before accepting paying customers.

**Open decisions:** initial games and stream profiles; transport and relay choice after 5G testing; pause-on-game-exit policy; reconnect grace period; pricing and key durations. [lore.md](lore.md) has the product requirements and historical architecture proposals.
