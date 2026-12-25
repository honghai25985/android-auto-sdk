# Architecture

The design of the Android Auto receiver SDK, for developers and integrators. Each `DS-nn` section names the requirements it covers. **Must** marks required design, not implemented behavior.

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [What belongs here](#what-belongs-here)
- [Overview](#overview)
- [DS-01 Crates and dependency rule](#ds-01-crates-and-dependency-rule)
- [DS-02 No-I/O core](#ds-02-no-io-core)
- [DS-03 Transport](#ds-03-transport)
- [DS-04 AOA setup](#ds-04-aoa-setup)
- [DS-05 Quality gates and documentation](#ds-05-quality-gates-and-documentation)
- [DS-06 Traceability](#ds-06-traceability)
- [DS-07 Credentials](#ds-07-credentials)
- [DS-08 Framing and reassembly](#ds-08-framing-and-reassembly)
- [DS-09 Session](#ds-09-session)
- [DS-10 Services](#ds-10-services)
- [DS-11 Video window](#ds-11-video-window)
- [Need to Confirm](#need-to-confirm)
- [Related documents](#related-documents)

## Prerequisites

Read the [requirements](requirements.md) for the meaning of the IDs.

## Assumptions

No official receiver specification or Google-issued credentials are available.

## What belongs here

This document says what the SDK must do and how it is divided. [Design](design.md) says how the current code does it.

| Content | Architecture (this document) | [Design](design.md) |
|---|---|---|
| Question it answers | What must be true? | How does the code do it? |
| Structure | Crates and their dependencies | Source files and types |
| Interfaces | Which ones an integrator implements, with samples | Their methods and how types relate |
| Behavior | Protocol between phone and head unit, rules | Calls between types and functions |
| Diagrams | Context, crates, states, protocol sequences | Class, call sequence and activity diagrams |
| Requirement coverage | `DS-nn` sections | None |
| Changes when | A rule, boundary or protocol fact changes | The code is restructured |

## Overview

The SDK is a library for the head-unit side of Android Auto projection. A head unit is the in-car device that shows the phone's screen. An integrator must be able to supply platform adapters and get a projection session without changing the core. For success, a phone must be able to project to the example application on Ubuntu x86_64 and on a Raspberry Pi 4B with no core source change between them.

The phone sends video and audio. The head unit sends touch, sensor values and microphone sound.

```mermaid
flowchart LR
    Phone[Android phone] <-->|"USB or TCP, TLS"| HU[Head unit application]
    HU --> Screen[Screen]
    Screen -->|touch| HU
    HU --> Speakers[Speakers]
    Mic[Microphone] --> HU
```

It is a hobby project, not a certified product. Out of scope:

- A complete in-vehicle infotainment (IVI) application.
- Shipping, downloading or extracting certificates or keys.
- Decoding, rendering or vehicle policy in the core, and custom cryptography.
- QNX and Android ports in version 1. The core must stay portable.
- A C or C++ API.
- Automotive SPICE, ISO 26262, ISO/SAE 21434 and certification work.

Work is split into milestones. [Verification](verification.md#milestone-status) lists the finished ones.

| Milestone | Name | Content | Exit criteria |
|---|---|---|---|
| M0 | Credential check | No SDK code: run an existing open head unit with the phone | The phone projects, or the scope is reconsidered |
| M1 | Foundation | Workspace, quality gates, transports, Android Open Accessory (AOA) setup, traceability | A phone enters accessory mode; I-01 to I-04, I-06, D-01, D-02, R-01 to R-04 pass |
| M2 | Session | Framing, Transport Layer Security (TLS), discovery, lifecycle, fake phone, runner | Authenticated session with a real phone; recovers after unplug |
| M3 | First demo | Video, touch, GStreamer adapter, example application | Projection usable by touch on x86_64 |
| M4 | Audio | Playback, microphone, focus | Navigation prompt lowers media volume; voice command works |
| M5 | Raspberry Pi 4B | Hardware video decode, replaceable pipelines | M3 and M4 scenarios pass on the board, except the voice command, which needs a microphone; T-07 |
| M6 | Extended | Wireless, keys, sensors, Bluetooth, Yocto layer | F-13 to F-16; I-07 |
| M7 | Hardening | Performance, soak, security review | T-01 to T-06 measured and reported |

Credentials are the main risk, so M0 tests them first. If a phone later rejects them, only the transport and AOA parts stay usable with a real phone.

## DS-01 Crates and dependency rule

Covers: I-01, I-03, I-04, I-06, I-07, Q-05, F-14, F-15, F-16, T-07

The crates sit in rings around the protocol core. Arrows point from a crate to what it depends on. A dependency that another path already implies is not drawn.

```mermaid
flowchart TD
    subgraph apps["Application"]
        App[aa-example]
    end
    subgraph adapters["Adapters: OS and board code"]
        Usb[aa-adapter-usb]
        Tcp[aa-adapter-tcp]
        Gst[aa-adapter-gstreamer]
    end
    subgraph sdk["Portable SDK"]
        Runtime[aa-runtime]
        Tls[aa-tls]
        Platform[aa-platform]
        Core((aa-core))
    end
    subgraph test["Test only"]
        Fake[aa-fake-phone]
    end

    App --> Usb
    App --> Tcp
    App --> Gst
    App --> Runtime
    App --> Tls
    Usb --> Platform
    Tcp --> Platform
    Gst --> Platform
    Runtime --> Platform
    Tls --> Core
    Platform --> Core
    Fake --> Core
    App -.->|tests| Fake
```

The developer tool `xtask` stands alone ([DS-06](#ds-06-traceability)).

An integrator connects the SDK to a platform by implementing these interfaces.

| Interface | Must be implemented | Sample implementation |
|---|---|---|
| `Host` | To use the runner | `App` (`aa-example`) |
| `TransportReader`, `TransportWriter` | Always | `ChunkReader`, `NusbOut` (`aa-adapter-usb`); `Reader`, `Writer` (`aa-adapter-tcp`) |
| `Tls` | Always; `aa-tls` provides it | `Connection`, made by `TlsClient` (`aa-tls`) |
| `VideoOutput` | For video | `GstDisplay` (`aa-adapter-gstreamer`) |
| `TouchSource` | For touch | `GstDisplay` (`aa-adapter-gstreamer`) |
| `AudioOutput` | For sound | `GstAudioOutput` (`aa-adapter-gstreamer`) |
| `AudioInput` | For the microphone | `GstAudioInput` (`aa-adapter-gstreamer`) |

[Design](design.md) shows the types and calls behind them.

| Crate | Responsibility |
|---|---|
| `aa-core` | Protocol core |
| `aa-platform` | Interfaces |
| `aa-runtime` | Default runner: one session after another |
| `aa-tls` | TLS client, with `rustls` and `ring` |
| `aa-adapter-*` | OS and board adapters |
| `aa-fake-phone` | Phone side of a session, for tests |
| `aa-example` | [Example application](running.md) |

Rules:

- The core must depend on no OS, transport, multimedia or GUI crate. Its only dependency is `prost`, for protobuf encoding.
- OS and board code must live only in adapter crates and applications. PC and Raspberry Pi builds differ only there and in configuration.
- Adapters implement the interfaces: transport, video, audio, input, storage and logging. An interface is added in the milestone that first needs it. Vehicle sensor, Bluetooth and wireless interfaces arrive in M6 unless a session needs them earlier.
- Each crate has its own `src/` and `tests/`.
- The SDK must be a Cargo workspace in Rust, with a semantically versioned Rust API and no C or C++ API. It is built from source.
- The minimum Rust version is 1.94, as Yocto 6.0 ships. Yocto 5.0 ships 1.75, so it needs the [meta-lts-mixins](https://git.yoctoproject.org/meta-lts-mixins/tree/?h=scarthgap/rust) `scarthgap/rust` layer, whose README says that not every Rust update is tested.
- The Yocto layer must be `meta-aa-receiver/`.
- The targets are Ubuntu x86_64, and 64-bit Raspberry Pi OS with desktop (Wayland) on a Raspberry Pi 4B with an HDMI display and USB touch.

## DS-02 No-I/O core

Covers: F-03, F-04, F-05, F-06, F-07, F-08, F-09, F-10, F-11, F-12, I-02, Q-01, Q-02

The core must be a single-threaded state machine that performs no input or output (I/O) and never calls the operating system.

- All external data is untrusted. Buffers and queues must be bounded.
- Time must enter the core as an argument, so that timeouts can be tested.
- TLS must run through a byte-in, byte-out interface of the core, so that the core needs no socket and no cryptography.
- The core forbids `unsafe` code.
- The runner must own the event loop: it moves bytes between the transport and the core, supplies time and passes events to the receiving adapters.

| Approach | Trade-off |
|---|---|
| No-I/O core (chosen) | Deterministic, easy to fuzz and port. Needs a runner as glue. |
| Core owns an event loop | Easier to integrate. Harder to test; threads leak into the core. |
| One thread per channel | Parallel processing. Most complex; ordering bugs are likely. |

Protocol sources are the public AOA documentation, then GPL-3.0 projects such as [aasdk](https://github.com/f1xpl/aasdk) and [openauto](https://github.com/f1xpl/openauto). Each protocol fact must record its source in the code that uses it. Those projects are a reference, not a base to fork: they run their own asynchronous I/O. Code and message definitions may be adapted from the project that the [README](../README.md) credits, with the copyright notices and attribution that its license requires.

## DS-03 Transport

Covers: F-02, F-07, F-13, I-05

USB bulk and TCP must use one transport interface that handles partial transfers. The fake phone stands in for a phone in tests.

```mermaid
flowchart LR
    Runner[aa-runtime] --> Transport["Transport interface"]
    Transport --> Usb["USB bulk"]
    Transport --> Tcp["TCP client"]
    Usb --> Phone[Phone]
    Tcp --> Dev["Head unit server on the phone"]
    Tcp --> Fake[aa-fake-phone]
```

- Over TCP, the SDK must be the client.
- The fake phone and session replay must allow tests without a phone.
- The fake phone must work in memory or over a connection that the caller opened. It must send video and report touches, so that the window can be tried without a phone.
- A wireless interface arrives in M6 unless a session needs it earlier.

## DS-04 AOA setup

Covers: F-01

The USB adapter must discover USB devices, switch the phone to accessory mode, and then hand a connected transport to the runner.

- If a phone is already in accessory mode, the adapter must open it without sending setup requests.
- After a failed session, the adapter must reset the phone that is in accessory mode before it connects again, because accessory protocol requests have no effect on it. It must wait a limited time for the phone to be listed again.
- Opening the accessory must be tried again until it succeeds or the time limit passes.

## DS-05 Quality gates and documentation

Covers: D-01, D-02, D-03, D-04, D-05, I-01, I-02, I-03, I-06, Q-01, Q-03, Q-05

Every automated gate must be a local script. A hosted build service must run the same scripts.

```mermaid
flowchart LR
    Change[Change] --> Ci["scripts/ci.sh"] --> Commit[Commit]
    Commit --> Release["scripts/release-check.sh"] --> Done[Milestone or release]
```

[Automated gates](verification.md#automated-gates) and [Release checks](verification.md#release-checks) list what each script runs. Strong rustdoc documentation is a primary goal. Fuzzing (testing with generated input) uses `cargo-fuzz`.

## DS-06 Traceability

Covers: R-01, R-02, R-03, R-04

`cargo xtask trace` must generate `docs/traceability.md`. The file is committed and not edited by hand.

A requirement moves through three states.

```mermaid
stateDiagram-v2
    [*] --> planned
    planned --> implemented: code names it
    implemented --> verified: a test or evidence passes
    planned --> verified: evidence alone passes
```

`verified` also needs that no manual test case is open or failed, and that no evidence failed. Such a case or evidence keeps the milestone unfinished.

Rules for the sources:

- The matrix must be built from `requirements.md`, the `DS-nn` headings and `Covers:` lines of `architecture.md`, `verification.md` and the tags in code and tests.
- A tag starts a doc line. A list is on one line and has no empty entry. A table row starts with `|`.
- A test function has no `Satisfies:` line, and a tagged test has no `ignore` or `cfg`. Test case IDs are unique and never reused, and so are requirement IDs.
- Text in a comment that looks like a tag but is not read as one is an error.
- All `.rs` files under `crates/` and `fuzz/` are read, except build output. Fenced examples and HTML comments are ignored.
- Results are `pass`, `fail` or `not run`. Evidence counts only if every row of the requirement has `pass`.

The matrix has the columns Requirement, Design, Code, Test case or evidence, and Status. Code and test links point to the file and line of the Rust item. The link text is the item path, such as `aa_core::Engine::receive`.

## DS-07 Credentials

Covers: F-05, F-18

The integrator must supply the certificate and private key of the head unit at run time, through the Rust API, as in-memory PEM (text encoding) data.

```mermaid
flowchart LR
    Files["Files of the integrator"] --> App[Application]
    App -->|"PEM data in memory"| Tls[aa-tls]
    Tls -->|"TLS client"| Core[aa-core]
```

- Without credentials, session start must fail with a clear error. There is no fallback.
- The example application must read the credentials from file paths given on the command line or in its configuration.
- Authentication must stay enabled. The head unit does not verify the certificate of the phone, because no trust anchor for phones exists.
- The SDK must never log or write the key.
- The repository, binaries and releases must contain no certificate or private key. `scripts/check-secrets.sh` rejects credential files.
- Tests must generate a temporary certificate at run time.

A phone may reject a certificate at any time, for example after an update. The project cannot prevent this.

## DS-08 Framing and reassembly

Covers: F-03, Q-01, Q-02

The link carries frames. A channel is a numbered stream of messages that shares the link with other channels. Numbers are big-endian.

| Field | Bytes | Meaning |
|---|---|---|
| Channel | 1 | Stream the frame belongs to |
| Flags | 1 | `0x01` first frame, `0x02` last frame, `0x04` control-type message on a service channel, `0x08` encrypted |
| Payload length | 2 | Bytes of payload |
| Total length | 4 | Only on a first frame that is not also the last one |
| Payload | as stated | Message bytes; a message starts with a 2-byte message ID |

- A frame with an unknown flag, or one that can never fit in the input buffer, must end the session.
- A sent message must be split into pieces of at most 16 KiB before encryption. An encrypted payload may be longer, up to what the length field can state.
- Buffered input, one message and all unfinished messages together must be bounded.
- The total length is only a hint. One over the message limit must be rejected.
- A continuation without a first frame, and a first frame while the channel has an unfinished message, must be rejected.
- Frames of different channels may interleave. Frames of one message must keep the same control and encrypted flags.

Source: [aasdk](https://github.com/f1xpl/aasdk) at `046b3b3`, and the sources in the code comments. See [Need to Confirm](#need-to-confirm), item 6.

## DS-09 Session

Covers: F-03, F-04, F-05, F-06, F-07, F-18, Q-02, Q-04

The session starts on channel 0, in this order. On each arrow, a number in brackets is the step, and the number in parentheses after the name is the message ID; the other sequence diagrams use the same form. The head unit is the TLS client.

```mermaid
sequenceDiagram
    participant H as Head unit
    participant P as Phone
    H->>P: [1] version request (1), 6.1
    P->>H: [2] version response (2), status 0xffff is incompatible, ping times
    H->>P: [3] TLS 1.2 handshake (3)
    P->>H: [4] TLS 1.2 handshake (3)
    H->>P: [5] authentication complete (4), status 0
    Note over H,P: encrypted from here
    P->>H: [6] service discovery request (5)
    H->>P: [7] service discovery response (6), identity and services
    loop one channel per service
        P->>H: [8] channel open request (7), priority and service ID
        H->>P: [9] channel open response (8), status 0
    end
    loop while running
        H->>P: [10] ping request (11), time in nanoseconds, either side
        P->>H: [11] ping response (12), same time
    end
    H->>P: [12] goodbye request (15), reason, either side, 1 is a user selection
    P->>H: [13] goodbye response (16)
```

The engine has these states. Any error ends the session.

```mermaid
stateDiagram-v2
    [*] --> Version
    Version --> Handshake: version accepted
    Handshake --> Discovery: authenticated
    Discovery --> Running: discovery answered
    Discovery --> Closing: caller shuts down
    Running --> Closing: caller shuts down
    Closing --> Closed: answer, or 1 s
    Running --> Closed: goodbye, silence or error
    Version --> Closed: error or shutdown
    Handshake --> Closed: error or shutdown
    Discovery --> Closed: error
```

- The runner must connect again after a session ends, with a pause that grows to at most 5 seconds.
- It must give up on an incompatible version, and on TLS failing twice in a row while no phone has accepted the head unit.
- After a failed session, it must have the link reset and discard input that is left over. A closed link needs no reset.

Message rules:

- The discovery request must not be read: it names the phone, which is personal data.
- A message that the current step does not expect must end the session. So must a second discovery request, decrypted data before authentication, and an encrypted or plaintext frame at the wrong time.
- The service list must hold only the services that the caller registered, each once, never channel 0. The service ID is the channel number, and channel frames carry the control flag.
- A channel must open only for a registered service, on its own number, once. Another open request, or a message on a channel that is not open, must end the session.
- Messages of a service that the caller runs must reach the caller with their body. The core runs the others ([DS-10](#ds-10-services)).

Time rules:

- The head unit must ping every 1.5 s. A session without any message for 5 s must end.
- The phone may ask for other ping times in its version response. A time outside 100 ms to 60 s, or unreadable, keeps the default. The timeout is at least two intervals.
- A session without a discovery request after 30 s must end.
- A goodbye of the phone must be answered and ends the session. A shutdown by the caller must say goodbye and end on the answer or after 1 s, or at once before authentication. After its own goodbye the head unit ignores other messages.

Limits and reporting:

- The caller must pass at most 16 KiB per call and then take the events. The default limit of 1024 events is above what one call can produce.
- Events and frames that wait, and bytes that wait to be read, must be bounded. Passing a limit ends the session.
- The reason for the end must be reported once, without received data. Printed events must hold no message bytes.
- After a TLS failure the TLS alert must stay ready to send.
- The runner must let its host act on the running session at least every 10 ms, so that input is not held back.

Source: aasdk at `046b3b3`, and the sources in the code comments. See [Need to Confirm](#need-to-confirm), item 2.

## DS-10 Services

Covers: F-06, F-08, F-09, F-10, F-11, F-12, Q-01, Q-02, Q-04

For each service that it knows, the core describes the service in the discovery response, answers its requests and reports typed events. It must not decode media. A service without a descriptor is run by the caller.

```mermaid
flowchart LR
    Core((aa-core)) --- Video["Video output"]
    Core --- Input["Touch input"]
    Core --- Sensor["Sensors"]
    Core --- Audio["Audio outputs: media, speech, system"]
    Core --- Mic["Microphone"]
```

The head unit must offer the audio outputs and the microphone, because openauto always offers them.

### Video

H.264 baseline, in one size and frame rate that the caller chooses. Both margins are sent as 0, which openauto's message definition requires.

```mermaid
sequenceDiagram
    participant P as Phone
    participant H as Head unit
    P->>H: [1] setup (0x8000), codec
    H->>P: [2] configuration (0x8003), ready, 1 unacknowledged
    H->>P: [3] video focus (0x8008), projected
    P->>H: [4] start (0x8001), session ID and configuration index
    P->>H: [5] codec configuration (0x0001)
    loop each picture
        P->>H: [6] data (0x0000), 8-byte timestamp in microseconds and video
        H->>P: [7] acknowledgement (0x8004), session ID, count 1, below 6
    end
    P->>H: [8] video focus request (0x8007), mode
    H->>P: [9] video focus (0x8008), projected
    P->>H: [10] stop (0x8002)
```

- A setup must be answered with the configuration, and then video focus. A setup for another codec must end the session.
- A phone below protocol major 6 must get one acknowledgement (session ID, count 1) for each media message.
- Media must reach the caller only between start and stop.
- The caller gets one stop for each start. A repeated start and a stray stop are not reported. The end of the session also ends the stream, without a stop event.
- A focus request must be answered with projected focus, and the caller must learn what the phone asked for. Modes 2 and 3 ask for the screen of the head unit; mode 4 is projected without input focus.
- The video focus is also sent unprompted after a setup, as openauto does. This is unverified.

### Touch and sensors

```mermaid
sequenceDiagram
    participant P as Phone
    participant H as Head unit
    P->>H: [1] key binding request (0x8002)
    H->>P: [2] key binding response (0x8003), status 0
    H->>P: [3] input report (0x8001), time and touch
    P->>H: [4] sensor request (0x8001), type
    H->>P: [5] sensor response (0x8002), status 0
    H->>P: [6] sensor value (0x8003), also on each change
```

- A touch holds the time in microseconds since the session started, every pointer (x, y, ID), the index of the changed one and the action. It must be refused unless it has 1 to 10 pointers, a valid index and positions inside the touchscreen.
- Sensor type 10 is night mode, 13 is driving status (0 unrestricted, 31 fully restricted).
- A sensor request must be answered with the response and then the current value. Night mode and driving status must be sent again when the caller changes them.
- A request for a sensor that is not offered must not be answered.
- Driving status is unrestricted until the caller restricts it. A caller that knows the vehicle state must set it in every new session, or the phone allows everything while the vehicle moves.
- F-10 asks for these sensors if the protocol needs them. openauto offers them, so this project treats them as required. No phone has confirmed it.

### Audio and focus

| Service | PCM format, 16 bits | Stream type |
|---|---|---|
| Media output | 48000 Hz, stereo | 3 |
| Speech output | 16000 Hz, mono | 1 |
| System output | 16000 Hz, mono | 2 |
| Microphone | 16000 Hz, mono | None |

An audio or microphone setup must be answered as a video setup, without video focus. The codec must be PCM. A phone below protocol major 5 must get one acknowledgement for each audio message.

```mermaid
sequenceDiagram
    participant P as Phone
    participant H as Head unit
    P->>H: [1] navigation focus request (0x000D), control channel
    H->>P: [2] navigation focus (0x000E), 2 the phone
    P->>H: [3] audio focus request (0x0012), control channel
    H->>P: [4] audio focus (0x0013)
    P->>H: [5] start (0x8001)
    loop while it plays
        P->>H: [6] data (0x0000), timestamp in microseconds and sound
        H->>P: [7] acknowledgement (0x8004), protocol below 5
    end
    P->>H: [8] stop (0x8002)
```

Audio focus requests are 1 gain, 2 and 3 gain for a while (3 over lowered sound) and 4 release. The answers are 1 held, 2 held for a while and 3 not held.

```mermaid
sequenceDiagram
    participant P as Phone
    participant H as Head unit
    P->>H: [1] microphone request (0x8005), open
    H->>P: [2] microphone response (0x8006), status 0, session 1
    H->>P: [3] start (0x8001), session 1, configuration 0
    loop while open
        H->>P: [4] data (0x0000), 8-byte timestamp in microseconds and sound
        P->>H: [5] acknowledgement (0x8004), ignored
    end
    P->>H: [6] close (0x8005), or stop (0x8002)
```

- A focus request must be answered at once, and the caller must learn of each audio focus request.
- The caller gets the start, the timed data and the stop of each audio stream.
- The adapter must play each stream as it arrives, also after a pause. More than one second of waiting audio must be dropped.
- The example application must lower media to 0.2 of its loudness while speech plays or the phone holds the focus for lowered sound.
- The microphone response and the start must be sent when the phone opens the microphone, and the caller must be told. The caller must be told when the phone closes it.
- Recorded sound must be refused while it is closed.
- Nothing may be recorded unless the phone has the microphone open. A session that ends must stop the recording.

Sources: the code comments; openauto at `aa90412` (`ServiceFactory.cpp`, `AudioService.cpp`, `AudioInputService.cpp`, `AndroidAutoEntity.cpp`, `VideoService.cpp`, `SensorService.cpp`, `InputService.cpp`); aasdk at `046b3b3` for the value 31. The microphone response that is used differs from openauto's. See [Need to Confirm](#need-to-confirm), items 9 and 10.

## DS-11 Video window

Covers: F-08, F-09, F-11, F-12, Q-01, Q-02

`aa-platform` must define a video output, which takes the encoded stream, and a touch source, which gives touches in pixels of the video. `aa-adapter-gstreamer` shows the video, reads touches, plays and records. The video sink provides the window, so the project has no user interface code.

| Approach | Trade-off |
|---|---|
| `GStreamer` bindings (chosen) | Window, decoder and input in one place. A large native dependency. |
| `gst-launch-1.0` as a subprocess | No dependency, but input events do not come back. |
| Own window and decoder | Much more code and more dependencies. |

Errors have two outcomes:

- An error of the sink, such as a closed window, must end the program.
- Another pipeline error, or more than 4 MiB of video waiting, must end only the session, so that the next one starts a new stream.
- After three such sessions in a row the program must end and say so. A minute of video without a failure must start the count again.

- Each piece of video is taken as one whole picture, so that it is shown at once.
- By default the video must be decoded in software (`avdec_h264`). A hardware decoder can hold each picture until the next one arrives; `vah264dec` of GStreamer 1.24.2 did so.
- The video decoder and sink, the audio sink and the microphone source must be replaceable.
- A replaceable part is a `gst-launch-1.0` description. It may name any element, so it must come from whoever runs the program, never from the phone. A sink that cannot be used must be refused.
- The adapter keeps what the protocol needs: the stream parser, the audio formats, the volume and the bounds.
- No call may block on the video. At most 256 window events may wait; more are dropped, and then every finger is lifted.
- A new stream must restart the pipeline and keep its window. A closed window must be noticed without video, also between sessions.
- A new session must start with no finger down. At most ten fingers are followed, with small numbers that stay while they touch. A touch that begins outside the video is ignored, and one that leaves it stays at its edge.
- Once a touchscreen is seen, the mouse pointer that follows it must not count.
- The `GStreamer` bindings must be behind a cargo feature that is off by default, so that the crate cross-compiles without `GStreamer` libraries.

## Need to Confirm

1. Whether a current Android Auto release accepts the test credentials of the developer. Without this, no real session is possible. Check with a real phone, and again after phone updates.
2. The session of [DS-09](#ds-09-session) comes from other projects. One phone on protocol 6.2 has completed version negotiation, TLS, discovery and channel opening ([TC-905](verification.md#tc-905)). Ping and goodbye are not confirmed with a phone, and other releases are untried. A wrong step would stop or end sessions. Check with a real phone.
3. Whether the developer head unit server on the phone accepts a TCP connection from the SDK. This affects testing without USB. Check with a real phone.
4. Whether a phone needs a zero-length packet after a USB write that ends on a packet boundary. The USB adapter sends none. Without it, the phone could hold back data. Check with a real phone.
5. Whether Linux has already selected USB configuration 1 when the phone returns in accessory mode. The USB adapter relies on this. It could claim the interface with one phone on Linux Mint 22.3. Check with other phones and hosts.
6. The frame layout of [DS-08](#ds-08-framing-and-reassembly) comes from other projects. One phone's video was shown with it ([TC-905](verification.md#tc-905)). The sources disagree on whether the total length counts plain or encrypted bytes. A wrong layout would stop sessions. Check with a real phone.
7. The ping times of [DS-09](#ds-09-session) come from other projects; their limits are choices of this project. A wrong rule would end healthy sessions. Check with a real phone.
8. Which fields of the discovery response a current release needs, and whether it accepts an empty service list. One phone accepted seven services ([TC-905](verification.md#tc-905)). A missing field could stop the session. Check with other releases.
9. Whether phones accept the focus answers and the microphone response of [DS-10](#ds-10-services). One phone accepted the microphone response ([TC-910](verification.md#tc-910)) and played on under the focus answers ([TC-908](verification.md#tc-908), [TC-909](verification.md#tc-909)). A wrong layout could stop the media. Check with other phones.
10. The messages of [DS-10](#ds-10-services) come from other projects. One phone sent video ([TC-905](verification.md#tc-905)) and took touch ([TC-906](verification.md#tc-906)); sensor use is not recorded. It is open whether protocol 6 really sends video without acknowledgements, and whether a phone needs the audio services, the video margins or both: with neither it went silent ([record](verification.md#first-run-with-services)). A wrong message could stop media or input. Check with a real phone.
11. Whether a phone sends exactly one picture in each video message, as [DS-11](#ds-11-video-window) assumes. If not, the picture would be damaged. Check with a real phone.

## Related documents

- [Design](design.md): modules, types and call sequences of the code.
- [Requirements](requirements.md)
- [Verification](verification.md)
- [USB setup](usb-setup.md)
