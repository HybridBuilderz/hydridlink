# Working on the single-PC host

- `hybrid-host/src/host.rs` is the default binary. FFmpeg owns capture surfaces through NVENC; do not route this path through the Rust BGRA downloader. `src/main.rs` is the opt-in `software-baseline` binary (`--features software-baseline --bin software-baseline`), which needs a native C++ compiler for OpenH264.
- On the gaming PC use `cargo +stable-gnu test --locked` and `cargo +stable-gnu build --release --locked`; the default MSVC toolchain lacks `link.exe`. After a release build, `scripts/test-loopback.ps1` verifies live encode, transport and decode without saving desktop content.
- Use the FFmpeg version in `README.md`; an encoder listed by `ffmpeg -encoders` can still require a newer NVENC driver API. Use `--capture dxgi` for GPU-path measurements: `auto` may fall back to GDI, whose CPU cost is different.
- In the software baseline, copy before DXGI `ReleaseFrame`, hold each pooled texture until the consumer is done, and serialize immediate-context operations with `D3DDevice::with_context`. The bounded queue drops incoming frames. Release uses `panic = "abort"`, so worker `catch_unwind` only helps in unwind builds.
