# Verification

This document describes how the requirements are checked and records the results. It is for developers, testers and reviewers.

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [Strategy](#strategy)
- [Automated gates](#automated-gates)
- [Release checks](#release-checks)
- [Verification methods](#verification-methods)
- [Evidence](#evidence)
- [Manual test cases](#manual-test-cases)
- [Milestone status](#milestone-status)
- [Need to Confirm](#need-to-confirm)
- [Related documents](#related-documents)

## Prerequisites

- For automated gates: `bash`, `git`, `pkg-config`, the `GStreamer` 1.22 development packages with its base, bad and libav plugins (see [Setup](setup.md#install-on-the-host)), the Rust toolchain from `rust-toolchain.toml`, the ARM64 cross linker `aarch64-linux-gnu-gcc` and [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) (`cargo +nightly install --locked cargo-deny`). The first run needs network access to download dependencies.
- For release checks, in addition: a nightly Rust toolchain, `cargo-fuzz` and `cargo-semver-checks` (`cargo +nightly install --locked cargo-fuzz cargo-semver-checks`).
- For real-phone checks: an Android phone with Android Auto and a USB data cable, and a certificate and private key that the developer supplies for internal testing. A Raspberry Pi 4B is needed from M5.

## Assumptions

The recorded results come from this environment:

- Host: Linux Mint 22.3 on x86_64, kernel 7.0.0-44-generic.
- Rust 1.94.1; for the sanitizer and fuzz runs, Rust 1.103.0-nightly (2026-12-23).
- cargo-deny 0.22.3, cargo-fuzz 0.13.2, cargo-semver-checks 0.52.0.
- ARM64 linker: `aarch64-linux-gnu-gcc` 13.3.0.

## Strategy

- Protocol logic must be unit-tested with mocks and fuzzed. No phone is needed.
- Transport and session tests must use the fake phone peer in automated runs and a real phone by hand.
- The developer runs the real-phone and Raspberry Pi checks. Results record the phone model, Android version and Android Auto version.
- Automated gates are local scripts. In this document, "CI" means these scripts.

## Automated gates

Run from the repository root:

```bash
sh scripts/ci.sh
```

Exit status 0 means that all gates pass. The script stops at the first failure. It checks:

1. Tracked files contain no credentials, and the check itself passes its test.
2. Code formatting.
3. Lints (static checks), including missing documentation. Gates 3 to 5 include every cargo feature.
4. The documentation build, without warnings.
5. All tests of the workspace.
6. `docs/traceability.md` matches its sources. The sources follow the rules in [DS-06](architecture.md#ds-06-traceability), contain no unknown ID and use each ID once, and finished milestones have no gap. Run `cargo xtask trace` to update the file.
7. The normal dependencies of `aa-core` are `prost` and what it needs, and the check of this passes its own test (I-04).
8. The workspace cross-compiles for ARM64 (I-03).
9. `Cargo.lock` and `fuzz/Cargo.lock` match their manifests, and the workspace builds with every feature and Rust 1.94 without network access after the dependencies are downloaded (I-06). The lock files are checked before any other cargo command.
10. Every dependency of the workspace and of `fuzz/` has a license that `deny.toml` allows, and comes from crates.io (Q-05).

## Release checks

These checks are slower. Run them before a milestone is finished or a release is made, on Linux x86_64, from the repository root:

```bash
sh scripts/release-check.sh
```

Exit status 0 means that all checks pass. The script stops at the first failure. It runs:

1. All automated gates.
2. All tests under AddressSanitizer, which includes leak detection (Q-03).
3. Each fuzz target (`engine_receive` and `wire_decode`) for 60 seconds.
4. A list of every dependency with its license (Q-05).
5. `cargo semver-checks` against the latest `v*` git tag that is not a pre-release (a tag with `-`) (I-01). Without such a tag it prints `semver check skipped: no tag`. A checkout without a release tag has no baseline. `aa-tls`, `aa-fake-phone`, `aa-runtime` and `aa-adapter-gstreamer` are excluded until a release tag holds them.

## Verification methods

This table states how each requirement must be checked. It is a plan, not a result.

| Method | Requirements |
|---|---|
| Unit test | F-02, F-03, F-04, F-06, F-09, F-10, F-14, F-15, Q-01, Q-02, Q-04, R-04 (test of the matrix generator) |
| Integration test | F-01, F-02, F-05, F-07 to F-16; I-05 (used by tests) |
| Real phone | F-01, F-07 |
| Fuzz test | F-03, Q-01 |
| Review | D-01, D-02 (content of each item), D-03, D-05, I-02 (with rustdoc), Q-04 |
| CI job | D-02 (`missing_docs` and `clippy::missing_docs_in_private_items`), D-04 (builds the site and the example), I-01 (`cargo-semver-checks`), I-03, I-04 (dependency check), I-06, Q-03, Q-05, R-01 (regenerates the matrix and fails on a difference), R-02, R-03 |
| Developer build | I-07 (Yocto builds on both releases) |
| Measurement | T-01 to T-07 |
| To be defined | F-17 |

The Q-01 status covers the buffered input length, the frame header, the order and flags of fragments, and the presence of a message ID. It also covers the session states up to the channels, ping with the settings the phone sends, and goodbye.

The F-03 status covers framing, fragmentation and reassembly against hand-written bytes. It also covers opening a channel and messages in both directions against a stand-in for TLS. It does not cover closing a channel. A real phone has opened channels and sent video ([TC-905](#tc-905)). The Q-02 status covers the input and reassembly buffers and the engine queues.

The `run` command of `aa-example` holds a session with the fake phone over TCP and stops on a line of input. With the `gstreamer` feature it was also run by hand against the fake phone program with `--video`: a window of 800 by 480 pixels opened on an X11 desktop and the video started. No script checks this, and no touch was made.

The F-04 and F-05 status covers the order of the session start against hand-written bytes and a stand-in for TLS. F-05 also covers the `aa-tls` handshake, decryption and encryption against an in-memory `rustls` server. A whole session, from the version request to the goodbye, also runs end to end between the core and `aa-fake-phone`, which shows that both sides of this project agree. The fake phone also serves over TCP, and there the runner starts a new session with real TLS after a disconnect, a broken frame, silence and a goodbye. I-05 covers only that fake phone, not session replay. With a real phone, authentication succeeds with a certificate it trusts ([TC-904](#tc-904)).

The F-06 status covers that the discovery response lists only registered services, and the descriptors of the video, touch, sensor, audio and microphone services. The F-12 status covers the microphone messages against hand-written bytes, the application against a stand-in microphone and the fake phone, and recording from a `GStreamer` test source; a real phone has answered voice requests ([TC-910](#tc-910)). The F-11 status covers the audio and focus messages against hand-written bytes, the lowering of media against stand-ins, and samples reaching a `GStreamer` sink without a sound device; a real phone's music has been heard ([TC-908](#tc-908)); music has been lowered under navigation prompts ([TC-909](#tc-909)); system sounds have not been checked with a phone. The F-08 status covers the video channel messages against hand-written bytes and a stand-in for TLS; its automated tests do not cover a hardware decoder. A real phone's screen was shown on a desktop ([TC-905](#tc-905)) and on a Raspberry Pi 4B ([TC-907](#tc-907)), there also once by hand with `v4l2h264dec` ([TC-911](#tc-911)). The F-09 and F-10 status covers the input and sensor messages the same way; a real phone has taken touch ([TC-906](#tc-906) and [TC-907](#tc-907)); no sensor use with a phone is recorded. In automated tests, the audio and focus messages use hand-written bytes only. Video data and a touch also cross a whole session with real TLS against `aa-fake-phone` (TC-191). The `GStreamer` adapter decodes a test clip and returns a press sent from its sink, without a window; touch on a real window has been tried by hand with an unrecorded input device ([TC-906](#tc-906)) and with a touchscreen ([TC-907](#tc-907)). The F-07 status covers the setup timeout, ping and goodbye against passed-in times. The runner of `aa-runtime` covers disconnection, recovery and reconnection against a scripted link and, over TCP, against the fake phone. With a real phone, reconnection after a lost link ([TC-902](#tc-902)) and after a physical USB unplug and replug ([TC-901](#tc-901)) both work, without a restart of the host application.

The F-18 status covers, with a real phone, that the SDK does not authenticate a session the phone's Android Auto app refuses, and still ends it cleanly ([TC-902](#tc-902) and [TC-903](#tc-903)).

The Q-04 status covers only that credential errors of `aa-tls` hold no key text and that a printed event of the core holds no message bytes. It does not cover any logging of audio, video or personal data beyond that.

The F-02 status covers TCP over loopback, and the byte stream logic for received USB bulk data against a mock. It does not cover writing over USB or real USB transfers; these have run by hand with one phone ([TC-905](#tc-905)).

The F-01 status covers the AOA setup requests and the discovery and reconnection logic against mocks, and one real-phone run ([TC-900](#manual-test-cases)). It does not cover other phones or hosts.

## Evidence

Record here the evidence for requirements checked by review, CI job, developer build or measurement. `Result` is `pass`, `fail` or `not run`. The rows below were checked on 2026-12-25 in the environment in [Assumptions](#assumptions), unless a row states its own date and machine. "Review" means reading the files, not a tool result.

| ID | Evidence | Result |
|---|---|---|
| I-01 | Review: the SDK is a Rust API only, with no C or C++ API, and its crates have version 0.2.0. `scripts/release-check.sh` compares the API with the latest release tag. | pass |
| I-02 | Review of the public items of `aa-core`, `aa-platform`, `aa-adapter-tcp`, `aa-adapter-usb`, `aa-adapter-gstreamer` and `aa-runtime`: ownership, thread safety, blocking and cancellation are stated or follow from the type. `aa-core` reports owned events that the caller polls. The callbacks are the methods of the `Host` trait of `aa-runtime`, which `run` calls on its own thread. | pass |
| I-03 | `scripts/release-check.sh` built the workspace for x86_64 and cross-compiled it for `aarch64-unknown-linux-gnu`. A manual `file target/aarch64-unknown-linux-gnu/debug/aa-example` reported an ARM aarch64 executable; no script checks this. No script runs anything on ARM64 hardware; the example application was built and run by hand on a Raspberry Pi 4B ([TC-907](#tc-907)). | pass |
| I-04 | `scripts/check-core-deps.sh`: the normal dependencies of `aa-core`, for all targets and features, are `prost` and the crates it needs. None is an OS, board, multimedia or GUI crate. | pass |
| I-06 | `cargo +1.94 build --workspace --all-features --offline --locked` into an empty target directory, after `cargo fetch --locked`. The network stayed connected; `--offline` stops cargo from using it. | pass |
| Q-03 | `scripts/release-check.sh`: all workspace tests, including documentation tests, passed under AddressSanitizer with leak detection on the nightly toolchain, and 60 s fuzz runs of `engine_receive` and `wire_decode` found no error. Scope: AddressSanitizer finds memory errors and leaks, not every kind of undefined behavior. No other sanitizer and no Miri ran, the standard library was not instrumented, and no test used a USB device. The workspace forbids `unsafe` code; dependencies contain some. | pass |
| Q-05 | `scripts/release-check.sh`: `cargo deny check licenses sources` passed and `cargo deny list` listed the license of every dependency, for the workspace and `fuzz/`. | pass |
| D-01 | Review of the headers of all Rust, shell and TOML files: each states identity, purpose, responsibilities, what it does not own, dependencies (or none) and, where relevant, constraints. Not covered: Markdown documents, `LICENSE` and generated files. | pass |
| D-02 | `scripts/ci.sh` rejects a missing rustdoc comment in the workspace crates, including tests. This lint does not cover trait implementation methods, documentation examples or `fuzz/`; those were searched and reviewed by hand, and `fuzz/`, with both targets, passed `cargo clippy` once. Content was reviewed in the SDK crates, `aa-example`, the tests, the fuzz targets and `xtask`: parameters, results, errors and panics are described where they apply; thread safety is not repeated where the types imply it. | pass |
| D-03 | Review of the protocol facts in `aa-adapter-usb`: AOA values cite the AOA documentation, two identification strings cite their source project with its revision, and unverified behavior is marked. Review of `aa_core::wire`: the frame layout, flag values, frame size cap and message ID size are cited by revision in the module header, referred to from DS-08, and marked unverified, as are the session start, discovery, channel, ping and goodbye values in `engine.rs` and DS-09, the field numbers in `messages.rs`, the service values in `engine/services.rs`, `engine/controls.rs`, `engine/audio.rs` and `config.rs` (which also cite openauto) and DS-10, the timeouts, ping times and goodbye wait in `liveness.rs` and the version request test vector in `crates/aa-core/tests/wire.rs`. Review of `aa-fake-phone`: its protocol values cite their sources by revision, those of projecting also openauto, and are marked unverified. Review of `aa-tls`: the TLS role, version and the unverified phone cite their sources and are marked unverified. Review of `aa-example`: the pixel density given to the phone cites openauto with its file and revision and is marked unverified. No other crate has protocol facts. | pass |
| D-05 | Review of all Rust sources (SDK crates, `aa-example`, tests, fuzz targets, `xtask`) and the shell scripts, for comments that restate the code and for places that lack a reason; no such place remains open. | pass |
| R-01 | `cargo xtask trace --check`, part of `scripts/ci.sh`, passed. | pass |
| T-07 | Measured on 2026-12-26: the same `aa-core` source builds and runs on x86_64 and on a Raspberry Pi 4B (aarch64). It has no code for a particular target. Revision `d3d0865` was built on both. | pass |

## Manual test cases

| ID | Test case | Verifies | Result |
|---|---|---|---|
| <a id="tc-900"></a>TC-900 | Connect a real phone over USB and run Android Open Accessory (AOA) setup. The phone enters accessory mode. | F-01 | pass |
| <a id="tc-901"></a>TC-901 | With a real phone in a running session, unplug the USB cable and plug it in again. The session ends and a new one starts. | F-07 | pass |
| <a id="tc-902"></a>TC-902 | Run `aa-example run` against a real phone over USB, with a certificate the phone's Android Auto app does not trust, until it is stopped. | F-01, F-02, F-07, F-18 | pass |
| <a id="tc-903"></a>TC-903 | In the same run, confirm that the session does not authenticate and still ends cleanly, because the phone's Android Auto app does not trust the certificate used. | F-18 | pass |
| <a id="tc-904"></a>TC-904 | Run `aa-example run` against a real phone over USB, with a certificate the phone's Android Auto app trusts, until it is stopped. | F-05, F-07 | pass |
| <a id="tc-905"></a>TC-905 | Run `aa-example run`, built with the `gstreamer` feature, against a real phone over USB with a certificate it trusts. The Android Auto screen of the phone appears in the window. | F-08 | pass |
| <a id="tc-906"></a>TC-906 | In a run as in TC-905, drag the map and touch buttons in the window. The phone reacts. | F-09 | pass |
| <a id="tc-907"></a>TC-907 | Run `aa-example run`, built on a Raspberry Pi 4B with the `gstreamer` feature, against a real phone, with a touchscreen. The Android Auto screen appears, and touch and two-finger zoom react. | F-08, F-09 | pass |
| <a id="tc-908"></a>TC-908 | Run `aa-example run`, built with the `gstreamer` feature, against a real phone, and play music on the phone. The music is heard. | F-11 | pass |
| <a id="tc-909"></a>TC-909 | In such a run, play music and start navigation in Google Maps. The music gets quieter during the spoken prompts. | F-11 | pass |
| <a id="tc-910"></a>TC-910 | In such a run, ask the phone's assistant a question by voice. The answer fits the question. | F-12 | pass |
| <a id="tc-911"></a>TC-911 | On a Raspberry Pi 4B, run the application with a phone and `--video "v4l2h264dec ! videoconvert ! xvimagesink"`. The picture is right, touch works and music is heard. | F-08, F-09, F-11 | pass |
| <a id="tc-912"></a>TC-912 | On a Raspberry Pi 4B, run `cargo test -p aa-adapter-gstreamer --features gstreamer --test pipeline -- --ignored`. The hardware decoder gives out one picture without waiting for the next. | F-08, Q-02 | pass |
| <a id="tc-913"></a>TC-913 | In the run of [TC-911](#tc-911), play music and start navigation in Google Maps. The music gets quieter during the spoken directions. | F-11 | pass |

TC-900 record. The developer ran the check on 2026-12-25 with the procedure in [USB setup](usb-setup.md):

| Item | Value |
|---|---|
| Phone | Samsung Galaxy A20 (SM-A205F/FS) |
| Android | 11 |
| Android Auto | 18.2.664664-release |
| Host | Linux Mint 22.3, x86_64 |
| Developer report | The steps, including the udev rule and `probe`, gave the expected results (`probe` success is the line `accessory open:` with the new ID) |
| Result | `lsusb` after the command showed `18d1:2d00` (Android Open Accessory device, accessory); the phone showed the Android Auto icon |

TC-901 record. The developer ran `aa-example run --cert <file> --key <file> --device 04e8:6860`, with a certificate and key obtained separately from the project and used with the developer's stated authorization, against the same phone as [TC-900](#tc-900). While the session was running, the developer unplugged the USB cable and plugged it back in:

| Item | Value |
|---|---|
| Observed | The link failed (`transport closed`); the automatic reset could not run because the device was already gone (`cannot reset the phone: ... transport closed`), and reconnection attempts reported `no USB device found` while the pause between them grew (1 s, 2 s, 4 s, 5 s). Once the cable was back in, the application reconnected on its own and reached `VersionAgreed`, `Authenticated` and `ServicesAdvertised` again, without a restart. |
| Conclusion | F-07's reconnect-without-a-restart holds for a real, physical disconnection and reattachment, not only for the protocol-level failures covered elsewhere. |

TC-902 and TC-903 record. The developer ran `aa-example run --cert <file> --key <file> --device vvvv:pppp`, with a self-signed certificate and key made for this run only, against the same phone as [TC-900](#tc-900):

| Item | Value |
|---|---|
| Observed | The phone entered accessory mode and stayed there. The application sent the version request over the USB bulk transport and the phone answered `VersionAgreed { major: 6, minor: 2 }`. No TLS handshake bytes came back from the phone; the session ended with `Closed(Timeout)`. The application reconnected three times on its own, with the pause between attempts growing (0.5 s, 1 s, 2 s, 4 s), and stopped cleanly on `Closed(LocalShutdown)` when told to. |
| Phone screen | "Android Auto encountered an error (Communication error -7)" |
| Conclusion | Accessory mode, the USB bulk transport, version negotiation and the runner's reconnection (F-01, F-02, F-07) work with this phone. Authentication correctly does not complete, and the session still ends cleanly, when the phone's Android Auto app does not trust the certificate used (F-18). No certificate the phone trusts was available to also check F-05 in this run; see [Need to Confirm](#need-to-confirm). |

TC-904 record. The developer ran the same command as [TC-901](#tc-901), against the same phone, with no disconnection:

| Item | Value |
|---|---|
| Observed | `VersionAgreed { major: 6, minor: 2 }`, `Authenticated`, `ServicesAdvertised`. The link later failed on its own (`transport timed out`); the application reconnected after 500 ms and reached `Authenticated` and `ServicesAdvertised` again, without a restart. |
| Phone screen | "Android Auto encountered an error (Communication error 2 - The phone and the car are running incompatible software)" |
| Conclusion | Authentication (F-05) succeeds with a real phone, given a certificate it trusts; the refusal in [TC-902](#tc-902) and [TC-903](#tc-903) (F-18) was specific to that other certificate, not to the TLS or authentication code. Service discovery completes, but the SDK offered no service at the time of this run (no video, audio or touch; see [Run with a phone](running.md#run-with-a-phone)), which is why the phone's own screen still reports an error after this point. |

TC-905 record. The developer ran `aa-example run`, built with the `gstreamer` feature, against a real phone over USB, after the audio and microphone services and the video margins were added:

| Item | Value |
|---|---|
| Observed | `VersionAgreed { major: 6, minor: 2 }`, `Authenticated`, `ServicesAdvertised`, `ChannelOpened` for channels 1 to 7, `VideoStarted`, `VideoFocusRequested { native: false }`. The Android Auto screen appeared in the window |
| Sound | None was heard, as expected: the audio is dropped |
| Touch | In a later report of the developer, dragging Google Maps and touching buttons worked ([TC-906](#tc-906)). The input device was not recorded |
| Conclusion | The phone accepts the services and projects (F-08) and takes touch (F-09). Both changes were made together, so which of them the phone needed is not known |

TC-907 record. The developer built and ran the application on a Raspberry Pi 4B running Debian 13 with the labwc compositor:

| Item | Value |
|---|---|
| Observed | The application showed the phone's screen, and the touchscreen worked. Pinching zoomed the map, but not around the point between the two fingers ([#43](https://github.com/honghai25985/android-auto-sdk/issues/43)) |
| Touch positions | The positions that `xvimagesink` received looked correct to the developer, but not smooth. In GStreamer 1.26.2, the event loop of `sys/xvimage/xvimagesink.c` reads input every 50 ms ([#44](https://github.com/honghai25985/android-auto-sdk/issues/44)) |
| Video | Looked fairly smooth; not measured. It is decoded in software |
| Phone model, Android and Android Auto versions | Not recorded |

TC-908 record. The developer reported that music could be played. The tested build gave the audio no play time, so a sound that follows a pause could be lost. That run did not use the present playback timing; see TC-909 and TC-910 for a later build. The computer, phone and sound device were not recorded.

TC-909 and TC-910 record. The developer reported these results from a later build:

| Item | Value |
|---|---|
| Navigation over music | The music dropped during the Maps prompts |
| Voice request | Questions to Gemini got the right answers |
| Not recorded | Whether the whole prompt was heard and the music came back afterwards, system sounds, and the computer, phone, sound device and microphone |

TC-911 record:

| Item | Value |
|---|---|
| Computer | Raspberry Pi 4B, Debian, labwc, GStreamer 1.26.2, a Samsung phone over USB |
| Developer report | Picture good, touch good, music good, smoothness possibly a little better than with software decoding |
| Navigation over music | The music got quieter during the spoken directions, as expected |
| Voice request | Not tried: the board has no microphone. The developer chose to finish M5 without it |
| Pinch zoom and taps | Pinch zoom was good. A menu that was touched and released at once opened right away |
| Printed at start | `v4l2h264dec0: 1 initial frames were not dequeued: bug in decoder`; the session went on |
| Decoder alone | In a separate measurement without a phone, `v4l2h264dec` gave out each of three pictures before the next was pushed |
| Processor use | Without a phone, against the fake phone at 800 by 480 with a still picture: 30 percent of one core with the default pipeline, 17 percent with `v4l2h264dec` |

TC-912 record: the test passed on a Raspberry Pi 4B with GStreamer 1.26.2.

### First run with services

The developer ran `aa-example run` with the `gstreamer` feature against the same phone as [TC-900](#tc-900), with a certificate the phone trusts. The application offered video, touch and sensors, but no audio and no video margins.

| Item | Value |
|---|---|
| Observed | `VersionAgreed { major: 6, minor: 2 }`, `Authenticated`, `ServicesAdvertised`, then `Closed(Timeout)`. No channel was opened and no video arrived |
| Phone screen | Not recorded |
| Conclusion | The phone went silent after service discovery. Why is not known; the missing audio services and video margins are the suspected causes, and [TC-905](#tc-905) followed once they were added |

## Milestone status

A milestone is listed here after each of its requirements meets these conditions: design, and either code with a test or recorded evidence; no manual test case is open or failed, and no evidence has failed.

Finished milestones: M1, M2, M3, M4, M5

## Need to Confirm

1. Whether a certificate the phone's Android Auto app trusts can be obtained for this project on an ongoing basis, and from where. [TC-901](#tc-901) and [TC-904](#tc-904) used one borrowed by the developer for that check only; no certificate is shipped with the SDK or committed to the repository, and none should be. Confirm a source the project itself can rely on with the project owner.

## Related documents

- [Requirements](requirements.md)
- [Architecture](architecture.md)
- [USB setup](usb-setup.md)
