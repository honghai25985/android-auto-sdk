# Architecture

This document describes the design of the Android Auto receiver SDK and the reasons for it. It is for developers and integrators. Each `DS-nn` section names the requirements it covers. Statements with **must** describe required design, not implemented behavior.

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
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

## Overview

The SDK must be a head-unit-side library for Android Auto projection. It is a hobby project, not a certified product and not an in-vehicle infotainment (IVI) application. An integrator must be able to supply platform adapters and get a projection session without changing the core. For success, a phone must be able to project to the example application on Ubuntu x86_64 and on a Raspberry Pi 4B with no core source change between them.

Only the `aa-core` crate, which so far decodes, encodes and reassembles protocol frames ([DS-08](#ds-08-framing-and-reassembly)) and runs the session start up to service discovery, the channels, ping and goodbye ([DS-09](#ds-09-session)) and the video, touch, sensor, audio and microphone services ([DS-10](#ds-10-services)), through a Transport Layer Security (TLS) interface that the `aa-tls` crate implements, the `aa-runtime` crate, which runs one session after another ([DS-09](#ds-09-session)), the `aa-fake-phone` crate, a library and program that acts as the phone ([DS-03](#ds-03-transport)), the `aa-platform` transport interface and its `aa-adapter-tcp` TCP adapter ([DS-03](#ds-03-transport)), the `aa-adapter-gstreamer` crate, which shows the video in a window, reads touches on it, plays the audio and records the microphone ([DS-11](#ds-11-video-window)), the `aa-adapter-usb` crate, which finds a phone, sends the AOA setup requests ([DS-04](#ds-04-aoa-setup)) and offers the same transport interface over USB bulk, the `aa-example` application, which has a `probe` command that switches a phone to accessory mode and a `run` command that holds sessions ([Running the example application](running.md)), and the `xtask` developer tool ([DS-06](#ds-06-traceability)) exist. With one phone, the USB code has switched it to accessory mode and opened it ([TC-900](verification.md#manual-test-cases)), and an authenticated session, with service discovery and reconnection after a lost link, has been reached with a certificate the phone trusts ([TC-904](verification.md#manual-test-cases)); the session also recovers from a physical USB unplug ([TC-901](verification.md#manual-test-cases)). With a certificate it does not trust, authentication correctly fails instead, though accessory mode, the transport and reconnection still work ([TC-902 and TC-903](verification.md#manual-test-cases)). All other parts below are design requirements.

| Milestone | Content | Exit criteria |
|---|---|---|
| M0 Credential check | No SDK code: the developer runs an existing open head unit with the phone | The phone projects, or the project scope is reconsidered |
| M1 Foundation | Repository layout, Cargo workspace, quality gates with ARM64 cross-build, rustdoc gate, core scaffold, USB and TCP transports, Android Open Accessory (AOA) setup, mocks, sanitizers, fuzz harness, traceability script | A phone enters accessory mode; I-01 to I-04, I-06, D-01, D-02, R-01 to R-04 pass |
| M2 Session | Framing, version, Transport Layer Security (TLS), service discovery, lifecycle, fake peer, runner | Authenticated session with a real phone; recovers after unplug |
| M3 First demo | Video, touch, GStreamer adapter, example application | Projection usable by touch on x86_64 |
| M4 Audio | Playback, microphone, focus | Navigation prompt lowers media volume; voice command works |
| M5 Raspberry Pi 4B | Hardware video decode, replaceable video and audio pipelines | M3 and M4 scenarios pass on the board, except the voice command, which needs a microphone; T-07 |
| M6 Extended | Wireless, keys, sensors, Bluetooth, Yocto layer | F-13 to F-16; I-07 |
| M7 Hardening | Performance, soak, security review | T-01 to T-06 measured and reported |

Credentials are the main risk, so M0 tests them first. If a phone later rejects them, only the transport and AOA parts stay usable with a real phone.

The following are out of scope:

- A complete IVI application.
- Shipping, downloading or extracting certificates or keys.
- Decoding, rendering or vehicle policy in the core.
- Custom cryptography.
- QNX and Android or Android Automotive OS ports in version 1. The core must stay portable.
- A C or C++ API.
- Automotive SPICE (ASPICE), ISO 26262, ISO/SAE 21434 and certification work.

## DS-01 Crates and dependency rule

Covers: I-01, I-03, I-04, I-06, I-07, Q-05, F-14, F-15, F-16, T-07

The SDK must be a Cargo workspace written in Rust, with a versioned Rust API and no C or C++ API. The minimum Rust version is 1.94, as shipped by Yocto 6.0. Yocto 5.0 ships Rust 1.75, so it needs the [meta-lts-mixins](https://git.yoctoproject.org/meta-lts-mixins/tree/?h=scarthgap/rust) `scarthgap/rust` layer. The README of that layer says that not every Rust update in it is tested.

Each crate has its own `src/` and `tests/`. The Yocto layer must be `meta-aa-receiver/`.

| Crate | Responsibility |
|---|---|
| `aa-core` | Protocol core |
| `aa-platform` | Interfaces (Rust traits) |
| `aa-runtime` | Default runner |
| `aa-tls` | TLS client, with `rustls` and `ring` |
| `aa-fake-phone` | Phone side of a session, for tests |
| `aa-adapter-*` | OS and board adapters |
| `aa-example` | Example application |

Arrows in the diagram point from a component to what it depends on.

```mermaid
flowchart TD
    App[Example application] --> Runner[Default runner]
    App --> Adapters[Platform adapters]
    Runner --> Core[Protocol core]
    Runner --> Ifaces[Platform interfaces]
    Adapters --> Ifaces
    Ifaces --> Core
```

The dependency rule: the core depends on no OS, transport, multimedia or GUI crate. Its only dependency is `prost`, for protobuf encoding. OS and board code must live only in adapter crates and example applications. PC and Raspberry Pi builds differ only there and in configuration.

- Adapters implement the interfaces: transport (the `nusb` USB library, TCP), video and audio (GStreamer, ALSA), input, microphone, storage and logging.
- An interface is added in the milestone that first needs it. Vehicle sensor, Bluetooth and wireless interfaces arrive in M6 unless a session needs them earlier.
- The core and the interfaces must follow semantic versioning. Everything is built from source.
- The targets are Ubuntu x86_64 and ARM64 Linux on the Raspberry Pi 4B, with 64-bit Raspberry Pi OS with desktop (Wayland) and an HDMI display with USB touch.

## DS-02 No-I/O core

Covers: F-03, F-04, F-05, F-06, F-07, F-08, F-09, F-10, F-11, F-12, I-02, Q-01, Q-02

The core must be a single-threaded state machine that performs no input or output (I/O) and never calls the operating system. Bytes and time go in. Events and bytes to send come out. It parses bytes, keeps session state and emits events. The core forbids `unsafe` code.

The default runner owns the event loop. It moves bytes between the transport and the core, supplies time, and passes events to the receiving adapters. Time enters the core as an argument, so timeouts are testable. All external data is untrusted, and buffers and queues must be bounded.

TLS must run through a byte-in, byte-out interface that the core defines. A separate crate implements it with `rustls`, so the core needs no socket and no cryptography.

| Approach | Trade-off |
|---|---|
| No-I/O core (chosen) | Deterministic, easy to fuzz and port. Needs a default runner as glue. |
| Core owns an event loop | Easier to integrate. Harder to test; threads leak into the core. |
| One thread per channel | Parallel processing. Most complex; ordering bugs are likely. |

The protocol sources are the public AOA documentation, then these GPL-3.0 projects: [aasdk](https://github.com/f1xpl/aasdk), [openauto](https://github.com/f1xpl/openauto) and [LIVI](https://github.com/f-io/LIVI). Each protocol fact must record its source. The existing C++ and Rust code runs its own asynchronous I/O, so it serves as a protocol reference, not as a base to fork. Parts of the LIVI `livi-aa` crate and its message definitions may be adapted. Reused code must keep its copyright notices, and LIVI code also requires the attribution in its `NOTICE` file.

## DS-03 Transport

Covers: F-02, F-07, F-13, I-05

USB bulk and TCP must use one transport interface that handles partial transfers. Over TCP, the SDK is the client. It must connect to the fake phone peer, or to the developer head unit server on the phone. The fake phone peer and session replay must allow tests without a phone. The `aa-fake-phone` crate acts as the phone for a whole session, in memory or over a connection that the caller opened, such as TCP. It must be able to send a video stream and report the touches it receives, so that the video window can be tried without a phone. A wireless interface arrives in M6 unless a session needs it earlier.

## DS-04 AOA setup

Covers: F-01

The USB adapter must discover USB devices, switch the phone to accessory mode with the AOA protocol, and then hand a connected transport to the runner.

```mermaid
sequenceDiagram
    participant A as USB adapter
    participant P as Phone
    participant R as Runner
    A->>P: AOA setup requests
    P-->>A: Reconnects in accessory mode
    A->>R: Connected transport
```

After a failed session, the USB adapter must reset the phone that is in accessory mode before it connects again, because requests of the accessory protocol have no effect on it, and must wait a limited time for it to be listed again. Opening the accessory must be tried again until it succeeds or the time limit passes.

## DS-05 Quality gates and documentation

Covers: D-01, D-02, D-03, D-04, D-05, I-01, I-02, I-03, I-06, Q-01, Q-03, Q-05

Strong rustdoc documentation is a primary goal, not a finishing step. Every automated gate must be a local script. A hosted build service must run the same scripts if the repository gets a remote. The gate scripts are `scripts/ci.sh`, run for every change, and `scripts/release-check.sh`, run for a milestone or release. [Verification](verification.md#automated-gates) lists the automated gates, and [Release checks](verification.md#release-checks) the slower ones. Fuzzing (testing with generated input) uses `cargo-fuzz`.

## DS-06 Traceability

Covers: R-01, R-02, R-03, R-04

A script must generate `docs/traceability.md` from the sources. The file is committed and is not edited by hand.

| Item | Source |
|---|---|
| Requirement | `F-`, `I-`, `Q-`, `D-`, `R-` and `T-` IDs in [Requirements](requirements.md). IDs are never reused. |
| Design | `DS-nn` headings in this document, each with the requirements it covers |
| Code | A doc comment line, such as `Satisfies: F-03, DS-02`, on the type or function that implements them |
| Automated test case | `Test case: TC-007` and `Verifies: F-03` in the doc comment of a `#[test]` function without `ignore` or `cfg`. Each ID is unique and never reused. |
| Manual test case and evidence | [Verification](verification.md) |

Rules for the sources:

- A tag starts a doc line. A list has no empty entry. A test function has no `Satisfies:` line.
- Text in any comment that looks like a tag but is not read as one is an error. Fenced examples in doc comments are ignored.
- All `.rs` files under `crates/` and `fuzz/` are read, except build output.
- HTML comments and fenced code blocks in the documents are ignored.
- Evidence and manual test results are `pass`, `fail` or `not run`. Evidence counts only if every row of the requirement has `pass`.
- A requirement with a `fail` or `not run` manual test case, or with `fail` evidence, is not `verified` and keeps its milestone unfinished.
- An ID list is on one line. A table row starts with `|`.

The matrix has these columns:

| Requirement | Design | Code | Test case or evidence | Status |
|---|---|---|---|---|
| ID link and title | `DS-nn` links | Links to Rust items | `TC-nnn` links or evidence | planned, implemented, verified |

A code or test entry links to the source file and line of the Rust item. The link text is the item path, such as `aa_core::Engine::receive`. `verified` means that a test or recorded evidence exists and passes, no manual test case is open or failed, and no evidence has failed. A requirement ID links to its row in the requirements. A test case ID links to its definition: a generated list in the matrix for automated tests, or the verification document for manual ones.

## DS-07 Credentials

Covers: F-05, F-18

The integrator must supply the head unit certificate and private key at run time, through the Rust API, as in-memory PEM (text encoding) data. `aa-tls` takes them. It does not verify the certificate of the phone, because no trust anchor for phones exists, so the head unit does not authenticate the phone. The example application must read them from file paths given on the command line or in its configuration.

- Without credentials, session start must fail with a clear error. There is no fallback.
- Authentication must stay enabled.
- The SDK must never log or write the key.
- The repository, binaries and releases must contain no certificate or private key. `scripts/check-secrets.sh` rejects credential files.
- Tests must generate a temporary certificate at run time.

A phone may reject a certificate at any time, for example after an update. The project cannot prevent this.

## DS-08 Framing and reassembly

Covers: F-03, Q-01, Q-02

The link carries frames. A channel is a numbered stream of messages that shares the link with other channels. The core must decode and encode this layout, with numbers in big-endian order:

| Field | Bytes | Meaning |
|---|---|---|
| Channel | 1 | Stream the frame belongs to |
| Flags | 1 | `0x01` first frame of a message, `0x02` last frame, `0x04` control-type message on a service channel, `0x08` encrypted payload |
| Payload length | 2 | Bytes of payload |
| Total length | 4 | Only on a first frame that is not also the last one |
| Payload | as stated | Message bytes |

- Other flag bits must be rejected.
- A sent message must be split into pieces of at most 16 KiB before encryption. An encrypted payload is longer than its piece, up to what the length field can state.
- Buffered input must be bounded. A frame that can never fit must be rejected from its header.
- The total length must be treated as a hint only. One over the message limit must be rejected.
- A message starts with a 2-byte message ID. A message longer than 16 KiB is sent as several frames. A continuation without a first frame, and a first frame while the channel has an unfinished message, must be rejected.
- Frames of different channels may interleave. Frames of one message must keep the same control and encrypted flags.
- One message, and all unfinished messages together, must be bounded. Passing the limit is an error.

The layout comes from [LIVI](https://github.com/f-io/LIVI) at revision `85a9bd2` and [aasdk](https://github.com/f1xpl/aasdk) at revision `046b3b3`. [Need to Confirm](#need-to-confirm) item 6 lists what is open.

## DS-09 Session

Covers: F-03, F-04, F-05, F-06, F-07, F-18, Q-02, Q-04

The core must take these steps in order on channel 0. Steps up to authentication complete are unencrypted, the later ones encrypted. The head unit is the TLS client.

| Step | Sender | Message ID | Content |
|---|---|---|---|
| Version request | Head unit | 1 | Major 6, minor 1 |
| Version response | Phone | 2 | Major, minor, status; `0xffff` means incompatible |
| TLS handshake | Both | 3 | TLS 1.2 handshake bytes |
| Authentication complete | Head unit | 4 | Status 0 |
| Service discovery request | Phone | 5 | Not read: it names the phone |
| Service discovery response | Head unit | 6 | Identity and services |

After discovery the phone opens one channel per service. The channel number is the service ID, and the frames carry the control flag.

| Message | Sender | Message ID | Content |
|---|---|---|---|
| Channel open request | Phone | 7 | Priority and service ID |
| Channel open response | Head unit | 8 | Status 0 |

Once the services are advertised, both sides ping on channel 0 to show that the link works.

| Message | Sender | Message ID | Content |
|---|---|---|---|
| Ping request | Either | 11 | Time of the sender, in nanoseconds |
| Ping response | The other side | 12 | The same time |

Either side ends a session by saying goodbye on channel 0.

| Message | Sender | Message ID | Content |
|---|---|---|---|
| Goodbye request | Either | 15 | Reason; 1 is a selection of the user |
| Goodbye response | The other side | 16 | Empty |

- The runner must connect again after a session ends, with a pause that grows to at most 5 seconds. It must give up on an incompatible version, and on TLS failing twice in a row while no phone has accepted the head unit.
- The runner must let its host act on the running session at least every 10 ms, so that input of the user is not held back.
- After a failed session, the runner must have the link reset and must discard input that is left over.
- A message that the current step does not expect must end the session.
- The caller must pass at most 16 KiB of received bytes per call and then take the events. The default event limit of 1024 is above what one such call can produce.
- Decrypted data before authentication complete must end the session.
- A frame must be unencrypted before authentication complete and encrypted after it.
- Events that wait to be read, and frames that wait to be sent, must be bounded. Passing a limit ends the session.
- The reason for the end of a session must be reported once, without received data.
- The service list must hold only the services that the caller registered, each once, never channel 0.
- A second discovery request must end the session.
- A channel must open only for a registered service, on its own number, once. Any other open request must end the session, and so must a message on a channel that is not open, other than channel 0.
- Messages on an open channel of a service that the caller runs must reach the caller with their body. The other services are run by the core ([DS-10](#ds-10-services)). The bytes that wait to be read must be bounded.
- Printed events must hold no message bytes.
- After discovery the head unit must ping every 1.5 s, and a session without any message from the phone for 5 s must end.
- The phone may ask for other ping times after the status of its version response. A time outside 100 ms to 60 s, or unreadable, must keep the default, and the timeout must be at least two intervals, so that a ping can be answered in time.
- A goodbye of the phone must be answered and end the session. A shutdown by the caller must say goodbye and end on the answer or after 1 s; before authentication it must end at once. After its own goodbye the head unit must ignore all other messages.
- After a TLS failure the TLS alert must stay ready to send.
- A session whose phone has not sent the discovery request 30 s after its start must end. The time is passed into the core, and the core names its next deadline.

The message order and values come from [LIVI](https://github.com/f-io/LIVI) at revision `85a9bd2` and [aasdk](https://github.com/f1xpl/aasdk) at revision `046b3b3`. [Need to Confirm](#need-to-confirm) item 2 lists what is open.

## DS-10 Services

Covers: F-06, F-08, F-09, F-10, F-11, F-12, Q-01, Q-02, Q-04

The core must run the protocol of each service that it knows: it describes the service in the discovery response, answers its requests and reports typed events. It must not decode media. A service without a descriptor is run by the caller.

Video is H.264 baseline in one size and frame rate that the caller chooses. Both margins must be sent as 0: openauto's message definition requires them.

| Message | Sender | Message ID | Content |
|---|---|---|---|
| Media data | Phone | 0 | 8 bytes of timestamp in microseconds, then video |
| Codec configuration | Phone | 1 | Video, without a timestamp |
| Setup | Phone | `0x8000` | Codec |
| Start | Phone | `0x8001` | Session ID, configuration index |
| Stop | Phone | `0x8002` | Empty |
| Configuration | Head unit | `0x8003` | Status 2 (ready), 1 unacknowledged message, configuration 0 |
| Acknowledgement | Head unit | `0x8004` | Session ID, count 1 |
| Video focus request | Phone | `0x8007` | Mode: 1 projected, 2 and 3 the screen of the head unit, 4 projected without input focus |
| Video focus | Head unit | `0x8008` | Mode 1, unsolicited false, also after a setup, as openauto's `VideoService.cpp` sends it; unverified |

- After a setup the head unit must answer with the configuration and give the phone video focus. A setup for another codec must end the session.
- Media data must reach the caller only between start and stop.
- A phone below protocol major 6 must get one acknowledgement for each media message.
- The caller must get one stop event for each start event. A repeated start is not reported, and a stop without a running stream is ignored. This holds while the session lasts: its end also ends a running stream, without a stop event.
- A focus request must be answered with projected focus, and the caller must learn what the phone asked for.

Touch input goes to the phone as an input report.

| Message | Sender | Message ID | Content |
|---|---|---|---|
| Input report | Head unit | `0x8001` | Time in microseconds since the session started, and a touch: every pointer (x, y, ID), the index of the one that changed and the action |
| Key binding request | Phone | `0x8002` | Keys it wants |
| Key binding response | Head unit | `0x8003` | Status 0 |

The sensor service offers driving status and night mode. F-10 asks for them if the protocol requires them: openauto (`SensorService.cpp`) and LIVI both offer them and answer the phone's subscription to the driving status, so this project treats them as required. No phone has confirmed it.

| Message | Sender | Message ID | Content |
|---|---|---|---|
| Sensor request | Phone | `0x8001` | Sensor type: 10 night mode, 13 driving status |
| Sensor response | Head unit | `0x8002` | Status 0 |
| Sensor values | Head unit | `0x8003` | Night mode, or driving status: 0 unrestricted, 31 fully restricted |

- A touch must be refused unless it has 1 to 10 pointers, an index of one of them and positions inside the advertised touchscreen.
- A sensor request must be answered with the response and then the current value. Night mode and the driving status must be sent again when the caller changes them.
- The driving status is unrestricted until the caller sets it to restricted. A caller that knows the vehicle state must set it, on the engine of every new session, or the phone allows everything while the vehicle moves.
- A request for a sensor that is not offered must not be answered.

The head unit must also offer audio outputs and a microphone, because openauto and LIVI always offer them. The core must pass the audio to the caller with its stream. The sound of the microphone comes from the caller.

| Service | Format | Stream type |
|---|---|---|
| Media output | PCM, 48000 Hz, 16 bits, stereo | 3 |
| Speech output | PCM, 16000 Hz, 16 bits, mono | 1 |
| System output | PCM, 16000 Hz, 16 bits, mono | 2 |
| Microphone | PCM, 16000 Hz, 16 bits, mono | None |

| Message | Sender | Channel | Message ID | Content |
|---|---|---|---|---|
| Microphone request | Phone | Microphone | `0x8005` | Whether to open |
| Microphone response | Head unit | Microphone | `0x8006` | Status 0, session 1 |
| Start | Head unit | Microphone | `0x8001` | Session 1, configuration 0 |
| Media data | Head unit | Microphone | 0 | 8 bytes of timestamp in microseconds since the session started, then sound |
| Stop | Phone | Microphone | `0x8002` | Empty |
| Acknowledgement | Phone | Microphone | `0x8004` | Ignored |
| Navigation focus request | Phone | Control | 13 | Focus it wants |
| Navigation focus | Head unit | Control | 14 | 2, the phone |
| Audio focus request | Phone | Control | 18 | 1 gain, 2 and 3 gain for a while, 4 release |
| Audio focus | Head unit | Control | 19 | 1 held, 2 held for a while, 3 not held |

- An audio or microphone setup is answered as a video setup, without video focus. The codec must be PCM.
- A phone below protocol major 5 must get one acknowledgement for each audio message.
- The caller must get the start, the data with its timestamp, and the stop of each audio stream, as for video.
- The caller must learn of each audio focus request: gain, gain for a while, gain for a while over lowered sound, or release.
- The adapter must play each stream as it arrives, also what follows a pause. More than one second of audio that waits must be dropped.
- The example application must lower media to 0.2 of its loudness while the speech stream runs or the phone holds the focus for lowered sound.
- A focus request must be answered at once.
- The microphone response and the start must be sent when the phone opens the microphone, and the caller must be told. The caller must be told when the phone closes it.
- Recorded sound must be refused while the microphone is not open. Nothing may be recorded unless the phone has it open, and a session that ends must stop the recording.

The audio and focus values come from LIVI at revision `85a9bd2` and from `ServiceFactory.cpp`, `AudioService.cpp`, `AudioInputService.cpp` and `AndroidAutoEntity.cpp` of openauto at `aa90412`. The two differ in the layout of the microphone response; LIVI's is used.

The message order and values come from [LIVI](https://github.com/f-io/LIVI) at revision `85a9bd2` and from `VideoService.cpp`, `SensorService.cpp` and `InputService.cpp` of [openauto](https://github.com/f1xpl/openauto). The driving status value 31 comes from [aasdk](https://github.com/f1xpl/aasdk) at revision `046b3b3`. [Need to Confirm](#need-to-confirm) item 10 lists what is open.

## DS-11 Video window

Covers: F-08, F-09, F-11, F-12, Q-01, Q-02

`aa-platform` must define a video output, which takes the encoded stream, and a touch source, which gives touches in pixels of the video. `aa-adapter-gstreamer` implements both with one `GStreamer` pipeline: the stream is decoded and shown by elements that the caller may choose, and the pointer events that the sink sends back become touches. The sink provides the window, so the project has no user interface code.

| Approach | Trade-off |
|---|---|
| `GStreamer` bindings (chosen) | Window, decoder and input in one place. A large native dependency. |
| `gst-launch-1.0` as a subprocess | No dependency, but the input events do not come back. |
| Own window and decoder | Much more code and more dependencies. |

The caller must be able to replace the decoder and video sink, the audio sink and the audio source with a `gst-launch-1.0` description. The adapter keeps the parts that the protocol needs: the video stream parser, the audio formats, the volume and the bounds. A description may name any element, so it must come from whoever runs the program, never from the phone.

By default the stream must be decoded in software (`avdec_h264` of the libav plugins). A hardware decoder can hold each picture until the next one arrives, which leaves a screen that stops changing one picture behind; `vah264dec` of GStreamer 1.24.2 did so.

That a phone sends one whole picture in each video message is unverified ([Need to Confirm](#need-to-confirm), item 11).

The bindings must be behind a cargo feature that is off by default, so that the crate cross-compiles without `GStreamer` libraries.

- A sink name that is not an element must be refused.
- No call may block on the video. More than 4 MiB of video that waits to be decoded must end the session, so that the next one starts a new stream. At most 256 window events may wait; more are dropped, and then every finger is lifted.
- A new stream must restart the pipeline and keep its window.
- An error of the sink, such as a closed window, must end the program. Another error of the pipeline must end only the session, so that the next one starts a new stream. After three sessions in a row in which the window could not keep up with or could not decode the video, the program must end and say so. A minute of video without such a failure must start the count again.
- Each piece of the stream is taken as one whole picture, so that it is shown at once.
- A closed window must be noticed without video, also between sessions, and must end the program.
- A new session must start with no finger down.
- At most ten fingers are followed, with small numbers that stay while they touch. A touch that begins outside the video is ignored, and one that leaves it stays at its edge.
- Once a touchscreen is seen, the mouse pointer that follows it must not count.

## Need to Confirm

1. Whether a current Android Auto release accepts the test credentials of the developer. Without this, no real session is possible. Check with a real phone in M0, and again after phone updates.
2. The session of [DS-09](#ds-09-session) comes from other projects. One phone on protocol 6.2 has completed version negotiation, the TLS handshake, service discovery and channel opening ([TC-905](verification.md#tc-905)). Ping and goodbye are not confirmed with a phone, and other releases are untried. A wrong step would stop or end sessions. Check with a real phone.
3. Whether the developer head unit server on the phone accepts a TCP connection from the SDK. This affects testing without USB. Check with a real phone.
4. Whether a phone needs a zero-length packet after a USB write that ends on a packet boundary. The USB adapter sends none. Without it, the phone could hold back the data until more arrives. Check with a real phone in M2.
5. Whether Linux has already selected USB configuration 1 when the phone returns in accessory mode. The AOA documentation asks the host to select it, and the USB adapter relies on the operating system for this. With one phone on Linux Mint 22.3, the adapter could claim the interface without selecting it. Check with other phones and hosts.
6. The frame layout of [DS-08](#ds-08-framing-and-reassembly) comes from other projects. One phone's video has been shown with it ([TC-905](verification.md#tc-905)). The sources disagree on whether the total length counts plaintext or encrypted bytes, and no run has checked which one a phone uses. A wrong layout would stop sessions with such a phone. Check with a real phone.
7. The ping times of [DS-09](#ds-09-session), and where the phone states its own, come from other projects. The limits on those times and the two-interval timeout are choices of this project. A wrong rule would end healthy sessions. Check with a real phone.
8. Which fields of the service discovery response a current Android Auto release needs, and whether it accepts an empty service list. One phone accepted the fields sent with seven services ([TC-905](verification.md#tc-905)); other releases are untried. A missing field could stop the session after authentication. Check with other releases.
9. Whether phones accept the focus answers and the microphone response of [DS-10](#ds-10-services). One phone accepted the microphone response ([TC-910](verification.md#tc-910)) and played on under the focus answers ([TC-908](verification.md#tc-908), [TC-909](verification.md#tc-909)); other releases are untried. The layouts differ between the sources. A wrong one could stop the media. Check with other phones.
10. The messages of [DS-10](#ds-10-services) come from other projects. One phone opened all channels and sent video ([TC-905](verification.md#tc-905)); it also took touch ([TC-906](verification.md#tc-906)). Sensor use is not recorded. It is also open whether a phone on protocol 6 really sends video without acknowledgements, and whether it needs the audio services, the video margins or both. In a run with neither, the phone went silent ([record](verification.md#first-run-with-services)). Why is not known. A wrong message could stop the media or the input. Check with a real phone.
11. Whether a phone sends exactly one picture in each video message, as [DS-11](#ds-11-video-window) assumes. If not, the picture would be damaged. Check with a real phone.

## Related documents

- [Requirements](requirements.md)
- [Verification](verification.md)
- [USB setup](usb-setup.md)
