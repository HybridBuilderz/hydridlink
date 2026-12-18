# HYBRID CLOUD --- Project Lore

*Last updated: 14 December 2026*

## 1. Project overview

**HYBRID CLOUD** is a pay-per-playing-time cloud gaming service. A
customer uses their own laptop or Android phone to play games running on
the business owner's gaming PC. The service is intended to be promoted
through Facebook, with one-time activation keys distributed manually
through channels such as Facebook or WhatsApp.

The initial goal is to build a practical, low-cost prototype using
existing hardware and a mobile 5G connection, then improve it as the
business earns money.

### Current phase decision (15 December 2026)

Build, run, and test the host on the gaming PC. Capture, NVENC encoding,
and stream output all run there. Use loopback playback for local tests;
the laptop is no longer part of the plan. Laptop relay and AMD encoder
comparisons below are historical proposals. See `README.md` for the
implemented video path and verification commands.

### Core principles

-   Keep the customer experience simple.
-   No mandatory customer registration or full account system.
-   Use one-time activation keys.
-   Charge for **actual playing time**, not continuous elapsed rental
    time.
-   The customer should only control the game, not the Windows desktop
    or the rest of the host PC.
-   Build the application logic in Rust, using proven system APIs and
    libraries where appropriate.
-   Keep resource usage very low and streaming quality high: keep
    frames on the GPU (zero-copy capture to hardware encode) and never
    move raw pixels through the CPU.
-   Start with one customer and one gaming PC at a time. Do not assume
    multi-user capacity.

## 2. Current hardware

### Gaming PC --- game host

The current HYBRID CLOUD gaming PC configuration supplied in the project
discussion:

  -----------------------------------------------------------------------
  Component                           Specification
  ----------------------------------- -----------------------------------
  CPU                                 Intel Core i7-7700, 4 cores / 8
                                      threads, 3.6 GHz base, up to 4.2
                                      GHz turbo

  Motherboard                         Gigabyte H270-Gaming 3, BIOS F9d

  GPU                                 NVIDIA GeForce GTX 1070 8GB

  RAM                                 32GB DDR4, currently operating at
                                      2133 MHz

  Storage                             Micron 512GB NVMe SSD and PNY CS900
                                      500GB SATA SSD

  PSU                                 Segotep AN750W

  Cooling                             240mm AIO and multiple case fans

  OS                                  Windows 11 (installed despite the
                                      7th-gen CPU not being officially
                                      supported)

  Network                             Realtek 8811CU USB Wi-Fi adapter;
                                      phone USB tethering is the intended
                                      initial internet connection
  -----------------------------------------------------------------------

The PC is considered suitable for an initial **single-user 1080p
cloud-gaming prototype**, subject to real-world testing. The i7-7700 may
become a CPU bottleneck in demanding games. The GTX 1070 is not intended
to serve multiple simultaneous demanding gaming sessions.

### Laptop --- proposed relay/streaming machine

  Component   Specification
  ----------- ----------------------------------------------
  Model       Lenovo 81W4
  CPU         AMD Ryzen 3 4300U
  GPU         Integrated AMD Radeon Vega graphics
  RAM         8GB
  Storage     250GB NVMe SSD
  Display     1366 × 768
  OS          Windows 10 Home Single Language, build 19045

The Ryzen 3 4300U is a 4-core / 4-thread mobile processor. The desktop
i7-7700 has 4 cores / 8 threads and a higher power budget, so the i7 is
generally the stronger sustained CPU for this workload. The laptop may
still be useful as a dedicated relay, network manager and
licensing/session machine.

## 3. Internet connection and current limitations

The initial plan is to use a mobile phone's **USB tethering** as the
gaming service's internet connection until the business generates enough
revenue to justify separate broadband.

A Fast.com test previously showed approximately:

-   Download: around 50 Mbps in one test; a later displayed result was
    around 33 Mbps.
-   Upload: around 60 Mbps.
-   Unloaded latency: around 20 ms.
-   Loaded latency: around 218 ms.

These are phone-side test results, not a verified measurement of the
gaming PC's actual end-to-end streaming performance. The high loaded
latency is a warning sign for bufferbloat/congestion and must be tested
under load.

Important constraints to investigate:

-   Mobile network congestion and changing 5G conditions.
-   Carrier tethering terms, fair-use policy and data limits.
-   CGNAT and the possibility that customers cannot directly connect
    inbound to the host.
-   Whether a public relay/VPS or connection-broker service is needed.
-   Data consumption per customer session.
-   Recovery behaviour during network loss.

USB tethering can avoid some local Wi-Fi interference, but it cannot
eliminate mobile-network congestion or loaded latency.

## 4. Customer devices and experience

The intended customer endpoints are:

-   **Windows EXE:** the preferred primary client for laptops/PCs, with
    keyboard, mouse, controller and fullscreen support.
-   **Android APK:** a mobile client with touch controls and Bluetooth
    controller support.
-   **Optional browser portal:** useful for information, payment
    instructions or a simple landing page; browser streaming is not a
    mandatory first milestone.

The intended customer flow:

1.  Customer discovers HYBRID CLOUD through Facebook.
2.  Customer pays through the manually agreed payment method.
3.  Owner issues a one-time activation key.
4.  Customer enters the key in the EXE or APK.
5.  The key is validated online and bound to the customer's device.
6.  Customer selects an available game and starts playing.
7.  Remaining playing time is shown in the client.
8.  When the balance is exhausted, the game/session is stopped.

Avoid building unnecessary registration, profiles or account-management
features for the initial release.

## 5. Playing-time licensing

The user explicitly chose **playing-time validity**. The customer's
balance should decrease only while an approved game is actually running,
rather than merely because a key has been activated or a session window
is open.

### Proposed activation and billing flow

1.  The owner creates a license with a defined number of
    seconds/minutes.
2.  The system generates a one-time key.
3.  Store a cryptographic hash of the key rather than the plaintext key.
4.  The customer submits the key from the client.
5.  A trusted server-side operation validates and atomically activates
    it.
6.  Activation binds the license to one device.
7.  The host confirms that the approved game process is running.
8.  The server-authoritative playing-time balance is charged while the
    game is active.
9.  Heartbeats keep the host, relay and licensing service in sync.
10. At zero balance, the host stops the game/session and marks the
    license expired.

### Proposed data model

Possible Supabase/Postgres tables:

-   `licenses`: license ID, key hash, total seconds, remaining seconds,
    bound device ID, activation timestamp and status.
-   `devices`: device binding and relevant device metadata.
-   `sessions`: license ID, start/end timestamps, last heartbeat and
    session status.
-   `usage_ledger`: immutable records of time consumed, refunds and
    administrative adjustments.

Possible license states:

`unused → active → expired` (with `revoked` available as an
administrative state).

Possible session states:

`inactive → starting → active → paused → active → expired/revoked`.

### Security and correctness requirements

-   Server time, not the customer's Windows clock, determines license
    validity.
-   Activation and balance updates must be atomic to prevent duplicate
    activation or concurrent use.
-   Never embed Supabase service-role credentials in the EXE or APK.
-   Use a trusted backend/Edge Function for privileged license
    operations.
-   Use signed or otherwise verifiable session authorization.
-   The host must enforce the balance; the customer UI must not be
    trusted to meter time.
-   Record consumption in an auditable usage ledger.
-   Bind each key to one device unless the owner deliberately resets or
    reissues it.

### Still undecided

The customer closing the game should probably pause the timer and
preserve the remaining balance, but this behaviour has not yet been
explicitly confirmed by the user.

A short network-disconnection grace period (60 seconds was discussed as
a possible starting point) is also only a proposal, not a final
decision. The final design must prevent unlimited offline play without
unfairly charging customers for time when the game cannot be used.

## 6. Game-only access and host security

Customers should control **only the approved game**, not the full
Windows PC.

The intended protections include:

-   A dedicated restricted Windows gaming account, separate from the
    owner's personal account.
-   A controlled launcher that starts only approved games.
-   OS-level application restrictions/kiosk controls where suitable.
-   Input forwarding limited to the active game session.
-   No access to the owner's files, settings, desktop, shell or
    administrative tools.
-   If a game crashes or closes, return to the controlled launcher
    rather than exposing the Windows desktop.
-   Clean up the session and reset relevant input/game state after each
    customer.

Input filtering inside the Rust application is not sufficient security
by itself. Restrictions must be enforced at the Windows account/OS level
as well. A single Windows PC is not automatically a secure multi-tenant
environment, which is another reason to begin with one customer at a
time.

## 7. Streaming and two-machine architecture

A new architecture idea is to use the desktop PC primarily for gaming
and a separate laptop for streaming/network communication.

### Proposed responsibilities

**Gaming PC --- HYBRID HOST**

-   Runs the actual game.
-   Captures the rendered game frames.
-   Receives customer input from the laptop.
-   Injects keyboard, mouse and controller input into the game.
-   Monitors the game process and reports whether the game is actively
    running.

**Laptop --- HYBRID RELAY**

-   Receives video data from the gaming PC.
-   Sends the video stream to the customer over the internet.
-   Receives customer keyboard, mouse and controller input.
-   Forwards that input to the gaming PC over the local network.
-   Handles connection coordination, session management and network
    monitoring.
-   Can coordinate license checks and usage reporting.

**Customer --- HYBRID CLIENT**

-   Displays the received video.
-   Captures keyboard, mouse, controller or touch input.
-   Sends input to the relay.
-   Displays remaining playing time and connection status.

### Bidirectional data flow

Video:

`Gaming PC → Laptop → Customer`

Input:

`Customer → Laptop → Gaming PC`

Both paths must operate concurrently with low latency.

### Important clarification: frames and video compression

A frame is one still image produced by the game. At 60 FPS, the system
produces 60 frames every second.

-   **Raw/uncompressed frames:** the pixel data for each image, without
    video compression. These are very large.
-   **Compressed video:** a video encoder represents the frames much
    more efficiently, often by encoding changes between frames and
    applying image compression.

For example, a 1920 × 1080 frame using 4 bytes per pixel at 60 FPS is
approximately 498 MB/s, or about 3.98 Gbit/s, before overhead. This is
far beyond a typical 60 Mbps mobile upload. Raw video should therefore
not be sent over the internet.

Raw 1080p60 RGBA also exceeds the practical capacity of ordinary Gigabit
Ethernet. If the PC and laptop are connected locally, either a faster
local link or compression before that link is required.

### The encoding-location decision is still open

Two possible approaches were discussed:

**Option A --- encode on the gaming PC**

1.  Capture the game frames.
2.  Encode them using the GTX 1070's NVIDIA NVENC hardware.
3.  Send compressed video to the laptop.
4.  Laptop relays the stream to the customer.

Advantages: avoids sending huge raw frames across the local network and
uses the gaming GPU's dedicated encoder.

**Option B --- send frames to the laptop and encode there**

1.  Capture frames on the gaming PC.
2.  Transfer them over a sufficiently fast local link.
3.  Encode using the laptop's AMD hardware video encoder.
4.  Stream compressed video to the customer.

This requires validating the laptop's capture/encoding pipeline and
local-link capacity. It may introduce extra copying, bandwidth and
latency. It should not be assumed to be faster or more efficient without
testing.

The discussion initially considered sending raw frames to the laptop,
but the bandwidth calculation showed that raw 1080p60 RGBA is too large
for ordinary Gigabit Ethernet. The preferred starting point is therefore
to test encoding on the GTX 1070 first.

## 8. GTX 1070, CUDA and NVENC

The GTX 1070 has 1,920 CUDA cores and a dedicated NVIDIA NVENC hardware
video encoder.

Important distinctions:

-   A 100% GPU usage reading does **not** mean every CUDA core is
    necessarily individually at 100%.
-   GPU rendering, CUDA workloads, memory transfers and video encoding
    are distinct activities/resources.
-   NVENC is dedicated encoding hardware, so it can encode video while
    the GPU is rendering a game.
-   NVENC is not completely free: frame capture, VRAM access, memory
    copies, GPU scheduling and overall resource contention can still add
    overhead or latency.
-   A GPU showing 100% 3D usage does not prove NVENC is unavailable.
    Actual encoding performance and frame delivery must be benchmarked.

This creates a potentially simpler architecture: let the GTX 1070 render
and NVENC-encode the game, while the laptop handles relay, networking,
licensing and session management.

The laptop's AMD hardware encoder remains an alternative to benchmark,
not a confirmed requirement.

## 9. Network Booster concept

The proposed Rust application's **Network Booster** should not pretend
to increase the actual speed of the user's internet connection. It
should measure conditions and adapt the stream.

Potential features:

-   Monitor latency, jitter and packet loss.
-   Monitor network interface throughput and link state.
-   Adaptive video bitrate and resolution.
-   Adjust frame rate or bitrate when congestion occurs.
-   Detect connection loss and attempt recovery.
-   Track data usage per customer/session.
-   Display honest diagnostics and measured values.
-   Use WebRTC congestion-control features where appropriate.
-   Coordinate bitrate changes with the encoder, including NVENC when
    encoding on the GTX 1070.

Never display invented or estimated values as if they were live
measurements.

## 10. Rust-oriented technical direction

The user wants HYBRID CLOUD application logic written in Rust. This does
not mean implementing codecs, operating-system APIs or network protocols
from scratch. Use mature libraries and system APIs through Rust bindings
where appropriate.

Possible building blocks to evaluate:

-   **Tokio:** asynchronous runtime.
-   **Axum:** HTTP/API backend where needed.
-   **Serde:** serialization.
-   **Supabase/Postgres:** remote license and session data.
-   **WebRTC:** real-time media and input transport, subject to testing.
-   **Windows capture APIs:** Desktop Duplication or other appropriate
    Windows capture paths.
-   **NVIDIA NVENC:** hardware video encoding on the GTX 1070.
-   **AMD hardware encoding:** possible laptop-side alternative.
-   **Windows input APIs:** controlled keyboard/mouse/controller input
    forwarding.

Supabase service-role credentials must remain server-side. The host and
customer applications should receive only limited, scoped authorization.

## 11. Development sequence

Avoid building every feature at once. Build a vertical slice and
validate the hardest technical risks early.

1.  **Local game streaming:** run a game on the GTX 1070 PC, capture it,
    encode it and verify playback on that PC over loopback.
2.  **Input return path:** send keyboard/mouse/controller input from the
    client back to the game.
3.  **Measure performance:** compare the same scene with capture off and
    with host-side NVENC enabled; measure latency, frame pacing, dropped
    frames, CPU/GPU use and network throughput.
4.  **Remote connection:** test over the intended USB-tethered 5G
    connection, including loaded latency and reconnect behaviour.
5.  **Customer client:** create the first Windows EXE client; add
    Android APK after the core stream works.
6.  **License system:** implement one-time keys, device binding,
    server-authoritative playing-time accounting and session heartbeats.
7.  **Game-only restrictions:** implement the restricted Windows gaming
    environment and verify that customers cannot access the desktop or
    personal files.
8.  **Network Booster:** add measured diagnostics and adaptive stream
    controls.
9.  **Admin workflow:** create a minimal private way to generate, revoke
    and inspect keys and usage.

Do not assume the system is ready for paying customers until remote
streaming, input latency, session accounting, disconnection handling and
host isolation have been tested.

## 12. Open decisions and questions

These are not final decisions yet:

-   Should closing the game automatically pause the license timer and
    preserve the remaining balance?
-   What exact reconnect grace period should apply after internet loss?
-   Will the gaming PC and laptop connect through Ethernet, Wi-Fi or a
    faster local link?
-   Should the GTX 1070 encode with NVENC, or should the laptop encode
    with AMD hardware?
-   Which transport and relay topology will work reliably through
    mobile-network CGNAT?
-   What initial resolution, frame rate and bitrate should be offered?
-   Which games will be approved for the first prototype?
-   What are the final customer prices and key durations?

## 13. Historical two-machine recommendation (superseded)

Start with one customer, one gaming PC and one laptop. First prove a
low-latency, two-way local stream.

**Recommended initial test architecture:**

-   Gaming PC runs the game, captures frames and uses GTX 1070 NVENC to
    encode.
-   Laptop acts as the network relay and session manager.
-   Customer receives compressed video and sends input through the
    laptop to the gaming PC.
-   Supabase handles online license state and playing-time records.
-   The host remains responsible for enforcing game access and the
    active session.

Only move encoding to the laptop if measurements show a clear advantage.
The purpose of the second machine is to offload networking and
service-management work---not to add unnecessary frame transfers or
latency.
