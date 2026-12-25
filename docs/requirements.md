# Requirements

This document lists what the Android Auto receiver SDK must do. A receiver (head unit) is the device that shows the phone's projected screen. The document is for integrators, developers and reviewers. Each requirement has a permanent ID that is never reused. These are requirements, not a description of existing behavior.

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [Functional requirements](#functional-requirements)
- [Interface and build requirements](#interface-and-build-requirements)
- [Quality requirements](#quality-requirements)
- [Documentation requirements](#documentation-requirements)
- [Traceability requirements](#traceability-requirements)
- [Performance and robustness targets](#performance-and-robustness-targets)
- [Need to Confirm](#need-to-confirm)
- [Related documents](#related-documents)

## Prerequisites

None.

## Assumptions

None.

## Functional requirements

Priority 0 (required first): F-01 to F-12 and F-18. Priority 1: F-13 to F-16. Priority 2: F-17.

| ID | Requirement | Milestone |
|---|---|---|
| <a id="f-01"></a>F-01 | The SDK must discover USB devices and switch them to Android Open Accessory (AOA) accessory mode. | M1 |
| <a id="f-02"></a>F-02 | The SDK must move bytes over USB bulk and TCP through one transport interface, including partial transfers. | M1 |
| <a id="f-03"></a>F-03 | The SDK must frame, reassemble and multiplex channels within configured size limits. | M2 |
| <a id="f-04"></a>F-04 | The SDK must negotiate the protocol version and report an incompatible one. | M2 |
| <a id="f-05"></a>F-05 | The SDK must authenticate and encrypt the session with supplied credentials. | M2 |
| <a id="f-06"></a>F-06 | The SDK must advertise only services that are configured and implemented. | M2 |
| <a id="f-07"></a>F-07 | The SDK must end the session cleanly on timeout, error or disconnect, and reconnect without a restart of the host application. | M2 |
| <a id="f-08"></a>F-08 | The SDK must deliver encoded video with timestamps and handle video focus. | M3 |
| <a id="f-09"></a>F-09 | The SDK must send touch events mapped to the configured display. | M3 |
| <a id="f-10"></a>F-10 | The SDK must provide driving status and night mode if the protocol requires them. | M3 |
| <a id="f-11"></a>F-11 | The SDK must deliver media, speech and system audio and handle audio focus. | M4 |
| <a id="f-12"></a>F-12 | The SDK must send microphone audio on request. | M4 |
| <a id="f-13"></a>F-13 | The SDK must support wireless bootstrap and Wi-Fi. | M6 |
| <a id="f-14"></a>F-14 | The SDK must send physical key and rotary events. | M6 |
| <a id="f-15"></a>F-15 | The SDK must provide vehicle and sensor data. | M6 |
| <a id="f-16"></a>F-16 | The SDK must coordinate Bluetooth and telephony. | M6 |
| <a id="f-17"></a>F-17 | The SDK must support additional displays and services. | later |
| <a id="f-18"></a>F-18 | The SDK must not authenticate a session the phone's Android Auto app refuses, and must end it cleanly. | M2 |

## Interface and build requirements

A semantic version tells users whether a new release breaks their code.

| ID | Requirement | Milestone |
|---|---|---|
| <a id="i-01"></a>I-01 | The SDK must expose a Rust API that follows semantic versioning. | M1 |
| <a id="i-02"></a>I-02 | The SDK must document ownership, event lifetime, thread safety, callback context and cancellation for every public item. | M1 |
| <a id="i-03"></a>I-03 | The SDK must build natively for x86_64 and cross-compile for ARM64. | M1 |
| <a id="i-04"></a>I-04 | The protocol core must not depend on OS, board, multimedia or graphical user interface (GUI) crates. | M1 |
| <a id="i-05"></a>I-05 | The SDK must ship a fake phone peer (a program that acts as the phone) and session replay. | M2 |
| <a id="i-06"></a>I-06 | The SDK must build offline from the committed `Cargo.lock` with Rust 1.94. | M1 |
| <a id="i-07"></a>I-07 | The SDK must provide one Yocto layer, compatible with Yocto 6.0 (wrynose) and 5.0 (scarthgap), that builds the example application for x86_64 and Raspberry Pi 4B images. | M5 |

## Quality requirements

These rules apply to all code that handles data or resources. Q-01 and Q-03 apply from M1 onward to every later milestone.

| ID | Requirement | Milestone |
|---|---|---|
| <a id="q-01"></a>Q-01 | Lengths, identifiers, types and states of external data must be validated before use. | M1 |
| <a id="q-02"></a>Q-02 | Queues and buffers must be bounded, with a defined rule for a full queue or buffer. | M2 |
| <a id="q-03"></a>Q-03 | Sanitizers (runtime error detectors) must report no leaks or undefined behavior. | M1 |
| <a id="q-04"></a>Q-04 | Logs must contain no keys, audio, video or personal data. | M2 |
| <a id="q-05"></a>Q-05 | Every dependency must be listed with its license. | M1 |

## Documentation requirements

Rustdoc is the documentation tool of Rust. D-01 to D-03 and D-05 apply from the first commit. D-04 grows with each milestone.

| ID | Requirement | Milestone |
|---|---|---|
| <a id="d-01"></a>D-01 | Every file must have a header: purpose, responsibilities, what it does not own, dependencies, constraints. | M1 |
| <a id="d-02"></a>D-02 | Every public and internal function, type and constant must have rustdoc with parameters (units, range), return value, errors, panics and thread safety. | M1 |
| <a id="d-03"></a>D-03 | Protocol code must cite the source of each protocol fact and mark unverified facts. | M1 |
| <a id="d-04"></a>D-04 | The rustdoc site must have a main page, a getting-started guide, an adapter-writing guide with a compiling example, module overviews, and Mermaid diagrams for session states and data flow. | M7 |
| <a id="d-05"></a>D-05 | Inline comments must explain intent, ordering, invariants, protocol behavior and trade-offs, so that a reader new to the project can follow the logic. They must not restate the code. | M1 |

## Traceability requirements

Traceability links each requirement to its design, code and tests. See [DS-06](architecture.md#ds-06-traceability). R-03 applies from M1 onward to every later milestone.

| ID | Requirement | Milestone |
|---|---|---|
| <a id="r-01"></a>R-01 | `docs/traceability.md` must match its sources. | M1 |
| <a id="r-02"></a>R-02 | Design, code and tests must contain no unknown ID. | M1 |
| <a id="r-03"></a>R-03 | Every requirement of a finished milestone must have design, code, and a test or recorded evidence. | M1 |
| <a id="r-04"></a>R-04 | Every requirement ID and test case ID in the traceability matrix must be a link to its definition. | M1 |

## Performance and robustness targets

These targets are goals. They are measured and reported in milestone M7 (T-07 in M5). They do not block a milestone.

| ID | Requirement | Milestone |
|---|---|---|
| <a id="t-01"></a>T-01 | The SDK should reach 1080p at 60 frames per second if the hardware allows it. | M7 |
| <a id="t-02"></a>T-02 | Touch-to-display delay should be at most 150 ms. | M7 |
| <a id="t-03"></a>T-03 | Audio/video synchronization error should be at most 50 ms. | M7 |
| <a id="t-04"></a>T-04 | Reconnection should complete within 5 s after the transport is available. | M7 |
| <a id="t-05"></a>T-05 | The SDK should run continuously for 24 h. | M7 |
| <a id="t-06"></a>T-06 | The SDK should pass 1,000 connect and disconnect cycles. | M7 |
| <a id="t-07"></a>T-07 | Supporting each target should need no source change in the protocol core. | M5 |

## Need to Confirm

1. F-10: whether the protocol requires driving status and night mode. This decides the scope of M3. Check against the protocol sources.
2. T-01: whether the Raspberry Pi 4B can reach 1080p at 60 frames per second. This limits the expected video quality. Measure on the board.

## Related documents

- [Architecture](architecture.md)
- [Verification](verification.md): how each requirement is checked
