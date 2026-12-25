# Design

How the current code implements the [architecture](architecture.md): source files, types and the calls between them. It is for developers who change the SDK or write an adapter. Protocol facts are not repeated here; see [What belongs here](architecture.md#what-belongs-here). **Must** marks a rule that a change must keep.

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [Build and language rules](#build-and-language-rules)
- [Modules](#modules)
- [Platform interfaces](#platform-interfaces)
- [Protocol core](#protocol-core)
- [Runner](#runner)
- [Example application](#example-application)
- [GStreamer adapter](#gstreamer-adapter)
- [USB adapter](#usb-adapter)
- [TCP adapter and TLS](#tcp-adapter-and-tls)
- [Test support](#test-support)
- [Related documents](#related-documents)

## Prerequisites

Basic Rust knowledge (traits and ownership) and the crate overview in [DS-01 Crates and dependency rule](architecture.md#ds-01-crates-and-dependency-rule).

## Assumptions

None.

## Build and language rules

Rules:

- The only dependency of `aa-core` is `prost`, for protobuf encoding. The core forbids `unsafe` code.
- `aa-tls` uses `rustls` and `ring`.
- Each crate has its own `src/`; all except `aa-platform` have `tests/`.
- The SDK must be a Cargo workspace in Rust, with a semantically versioned Rust API and no C or C++ API. It is built from source.
- The minimum Rust version is 1.94, as Yocto 6.0 ships. Yocto 5.0 ships 1.75, so it needs the [meta-lts-mixins](https://git.yoctoproject.org/meta-lts-mixins/tree/?h=scarthgap/rust) `scarthgap/rust` layer, whose README says that not every Rust update is tested.
- The Yocto layer must be `meta-aa-receiver/`.

## Modules

Each crate is a few source files. The table says what each one does. It leaves out crate roots that only declare modules.

| Crate | File | Content |
|---|---|---|
| `aa-core` | [`wire.rs`](../crates/aa-core/src/wire.rs) | Frames: decoding, fragmenting and reassembly |
| | [`transmit.rs`](../crates/aa-core/src/transmit.rs) | Bounded queue of frames to send |
| | [`messages.rs`](../crates/aa-core/src/messages.rs) | Protobuf message types |
| | [`engine.rs`](../crates/aa-core/src/engine.rs) | Session state machine and control channel |
| | [`engine/services.rs`](../crates/aa-core/src/engine/services.rs) | Service entries, dispatch and video |
| | [`engine/audio.rs`](../crates/aa-core/src/engine/audio.rs) | Audio, microphone and focus |
| | [`engine/controls.rs`](../crates/aa-core/src/engine/controls.rs) | Touch and sensors |
| | [`config.rs`](../crates/aa-core/src/config.rs), [`limits.rs`](../crates/aa-core/src/limits.rs) | Head unit description and buffer limits |
| | [`liveness.rs`](../crates/aa-core/src/liveness.rs) | Deadlines and pings |
| | [`tls.rs`](../crates/aa-core/src/tls.rs), [`error.rs`](../crates/aa-core/src/error.rs) | TLS interface and errors |
| `aa-platform` | [`lib.rs`](../crates/aa-platform/src/lib.rs) | Platform traits and their error types |
| `aa-runtime` | [`lib.rs`](../crates/aa-runtime/src/lib.rs) | Event loop and reconnection |
| `aa-tls` | [`lib.rs`](../crates/aa-tls/src/lib.rs) | TLS with rustls |
| `aa-adapter-usb` | [`device.rs`](../crates/aa-adapter-usb/src/device.rs) | Finds, switches, opens and resets the phone |
| | [`aoa.rs`](../crates/aa-adapter-usb/src/aoa.rs) | Android Open Accessory (AOA) requests |
| | [`bulk.rs`](../crates/aa-adapter-usb/src/bulk.rs) | Byte stream over bulk endpoints |
| `aa-adapter-tcp` | [`lib.rs`](../crates/aa-adapter-tcp/src/lib.rs) | Byte stream over a socket |
| `aa-adapter-gstreamer` | [`display.rs`](../crates/aa-adapter-gstreamer/src/display.rs) | Video window and its events |
| | [`tracker.rs`](../crates/aa-adapter-gstreamer/src/tracker.rs) | Pointer events to touch samples |
| | [`audio.rs`](../crates/aa-adapter-gstreamer/src/audio.rs) | Speaker and microphone |
| | [`part.rs`](../crates/aa-adapter-gstreamer/src/part.rs) | Builds the replaceable part of a pipeline |
| `aa-example` | [`main.rs`](../crates/aa-example/src/main.rs) | Command line |
| | [`session.rs`](../crates/aa-example/src/session.rs) | The host of the runner |
| | [`sound.rs`](../crates/aa-example/src/sound.rs) | Three speaker streams; lowers media while the phone speaks |
| `aa-fake-phone` | [`lib.rs`](../crates/aa-fake-phone/src/lib.rs), [`projection.rs`](../crates/aa-fake-phone/src/projection.rs) | Scripted phone for tests |
| | [`verifier.rs`](../crates/aa-fake-phone/src/verifier.rs), [`main.rs`](../crates/aa-fake-phone/src/main.rs) | Checks the head unit certificate; command line |

## Platform interfaces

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

`Host` is a trait of `aa-runtime` and `Tls` one of `aa-core`. The platform traits are in `aa-platform`. In the diagram, hollow arrows mean "implements".

```mermaid
classDiagram
    direction LR
    class VideoOutput {
        <<trait>>
        +restart()
        +push(data, timestamp_us)
        +check()
    }
    class TouchSource {
        <<trait>>
        +poll_touch()
        +reset_touch()
    }
    class AudioOutput {
        <<trait>>
        +push(samples)
        +set_volume(volume)
    }
    class AudioInput {
        <<trait>>
        +start()
        +stop()
        +poll()
    }
    class TransportReader {
        <<trait>>
        +read(buf, timeout)
    }
    class TransportWriter {
        <<trait>>
        +write_all(data, timeout)
    }
    class Transport {
        +reader
        +writer
    }
    Transport *-- TransportReader
    Transport *-- TransportWriter
    VideoOutput <|.. GstDisplay
    TouchSource <|.. GstDisplay
    AudioOutput <|.. GstAudioOutput
    AudioInput <|.. GstAudioInput
    TransportReader <|.. ChunkReader
    TransportWriter <|.. NusbOut
    TransportReader <|.. Reader
    TransportWriter <|.. Writer
```

A `Transport` is a reader and a writer, so that they can be used separately. All transport types are `Send`.

## Protocol core

`Engine` owns the whole state of one session. The caller gives it bytes and time, then takes frames to send and events.

```mermaid
flowchart LR
    In[Received bytes] --> Engine((Engine))
    Time[Current time] --> Engine
    Calls["Caller: touch, microphone, shutdown"] --> Engine
    Engine --> Out[Bytes to send]
    Engine --> Events[Typed events]
    Engine --> Deadline[Next deadline]
    Engine <-->|bytes| Tls["Tls interface"]
```

Its main parts are these.

```mermaid
classDiagram
    direction LR
    class Engine {
        +receive(bytes, now)
        +tick(now)
        +shutdown(now)
        +next_deadline()
        +poll_transmit()
        +poll_event()
        +send_message(channel, id, body)
        +send_touch(action, action_index, pointers, now)
        +send_microphone(samples, now)
        +set_night_mode(night)
        +set_driving_restricted(restricted)
    }
    class Tls {
        <<trait>>
        +read_tls(input, plaintext)
        +write_plaintext(plaintext)
        +take_output(out)
        +is_handshaking()
    }
    Engine *-- FrameDecoder
    Engine *-- Assembler
    Engine *-- SendQueue
    Engine *-- Liveness
    Engine *-- Tls
    Engine *-- HeadUnit
    Engine ..> Event : queues
    HeadUnit *-- "0..*" Service
    Service *-- ServiceKind
```

Incoming bytes pass through these steps. Each complete message goes to the control channel handlers or to the handler of its service.

```mermaid
sequenceDiagram
    participant C as Caller
    participant E as Engine
    participant D as FrameDecoder
    participant T as Tls
    participant A as Assembler
    participant Q as SendQueue
    C->>E: receive(bytes, now)
    E->>E: tick(now)
    E->>D: push(bytes)
    loop while next_frame() gives a frame
        opt encrypted frame
            E->>T: read_tls(payload)
            T-->>E: plaintext
        end
        E->>A: push(frame)
        opt the message is complete
            E->>E: handle_message(message)
            E->>Q: queue the answers
        end
    end
    C->>E: poll_event() and poll_transmit()
```

The receive path ends the session at the first failed check.

```mermaid
flowchart LR
    Bytes[Bytes] --> Decode["Decode frame"]
    Decode --> Decrypt["Decrypt, if encrypted"]
    Decrypt --> Join["Join frames per channel"]
    Join --> Message[Message]
    Decode -.->|"unknown flag, can never fit"| Reject[End the session]
    Join -.->|"bad order, over a limit"| Reject
```

`handle_message` chooses by state, channel and message ID. For a service channel, `on_service_message` chooses by `ServiceKind`: `on_video`, `on_input`, `on_sensor`, `on_audio` or `on_microphone`.

A full event queue or send queue closes the session.

Rules:

- The caller must pass at most 16 KiB per call and then take the events. The default limit of 1024 events is above what one call can produce.
- Events and frames that wait, and bytes that wait to be read, must be bounded. Passing a limit ends the session.
- The reason for the end must be reported once, without received data. Printed events must hold no message bytes.
- After a TLS failure the TLS alert must stay ready to send.
- The runner must let its host act on the running session at least every 10 ms, so that input is not held back.
- Media must reach the caller only between start and stop.
- The caller gets one stop for each start. A repeated start and a stray stop are not reported. The end of the session also ends the stream, without a stop event.
- A touch holds the time in microseconds since the session started, every pointer (x, y, ID), the index of the changed one and the action. It must be refused unless it has 1 to 10 pointers, a valid index and positions inside the touchscreen.
- Driving status is unrestricted until the caller restricts it. A caller that knows the vehicle state must set it in every new session, or the phone allows everything while the vehicle moves.
- A focus request must be answered at once, and the caller must learn of each audio focus request.
- The caller gets the start, the timed data and the stop of each audio stream.

## Runner

`run` is generic over a `Host`, which supplies transports and engines and takes reports.

```mermaid
classDiagram
    direction LR
    class Host {
        <<trait>>
        +connect(attempt)
        +engine(now)
        +drive(engine, now)
        +report(report)
    }
    class Options {
        +first_pause
        +max_pause
    }
    class Attempt {
        <<enumeration>>
        Fresh
        Recover
    }
    class Fatal {
        <<enumeration>>
        IncompatibleVersion
        Tls
        Setup
    }
    class run {
        <<function>>
        +run(host, options, stop)
    }
    run ..> Host
    run ..> Options
    Host ..> Attempt
    run ..> Fatal : returns
```

`run` makes one session after another. `judge` decides from the end of a session whether to give up, and how to connect next.

```mermaid
sequenceDiagram
    participant R as run
    participant H as Host
    participant S as session
    participant J as judge
    loop until stopped
        R->>H: connect(attempt)
        opt attempt is Recover
            R->>R: discard_input(link)
        end
        R->>H: engine(now)
        R->>S: session(host, link, engine)
        S-->>R: closed or link lost
        R->>J: judge(end, history)
        J-->>R: next attempt, or Fatal
        R->>H: report(Waiting)
        R->>R: sleep_unless(stop, pause)
    end
```

A failed `connect` skips to the pause. One turn of `session` is below.

```mermaid
sequenceDiagram
    participant S as session
    participant H as Host
    participant E as Engine
    participant L as Transport
    opt stop is set
        S->>E: shutdown(now)
    end
    S->>H: drive(engine, now)
    S->>E: poll_event()
    S->>H: report(Event)
    S->>E: poll_transmit()
    S->>L: write_all(frame)
    S->>L: read(buf, wait)
    alt bytes arrived
        S->>E: receive(bytes, now)
    else timeout
        S->>E: tick(now)
    end
```

What `judge` and `run` do with the end of a session:

```mermaid
flowchart TD
    Connect[Connect] --> Session[Session]
    Session --> Ends{Why did it end?}
    Ends -->|"version incompatible"| Stop[Give up]
    Ends -->|"TLS failed twice, never accepted"| Stop
    Ends -->|"goodbye or closed link"| Short[Pause]
    Ends -->|other failure| Long[Pause]
    Short --> Connect
    Long --> Reset["Reset the link, drop old input"]
    Reset --> Connect
```

Rules:

- The runner must connect again after a session ends, with a pause that grows to at most 5 seconds.
- It must give up on an incompatible version, and on TLS failing twice in a row while no phone has accepted the head unit.
- After a failed session, it must have the link reset and discard input that is left over. A closed link needs no reset.

## Example application

`App` is the `Host` of the example. It owns the window, the speakers and the microphone.

```mermaid
classDiagram
    direction LR
    class Host {
        <<trait>>
    }
    class Screen {
        <<trait>>
    }
    class Sound {
        +handle(event)
        +reset()
    }
    Host <|.. App
    App *-- TlsClient
    App o-- Screen : window
    App o-- Sound : speakers
    App o-- AudioInput : microphone
    Sound *-- "3" AudioOutput
    VideoOutput <|-- Screen
    TouchSource <|-- Screen
```

Start-up reads the credentials, opens the window and speakers, prepares the microphone and hands `App` to the runner. A missing speaker or microphone does not stop the program.

```mermaid
sequenceDiagram
    participant M as main
    participant C as run_command
    participant T as TlsClient
    participant A as App
    participant R as run
    M->>C: run_command(settings)
    C->>T: new(certificate, key)
    C->>C: open_screen(pipelines)
    C->>A: new(tls, link, screen)
    C->>C: open_sound and open_microphone
    C->>C: stop_on_input (Enter stops)
    C->>R: run(app, options, stop)
```

For each session, `engine` lists the services. It offers them only when there is a window. During the session, the runner calls `drive` and `report`.

```mermaid
sequenceDiagram
    participant R as Runner
    participant A as App
    participant S as Screen
    participant N as Sound
    participant I as AudioInput
    participant E as Engine
    R->>A: drive(engine, now)
    A->>S: check()
    A->>I: poll()
    A->>E: send_microphone(samples)
    A->>S: poll_touch()
    A->>E: send_touch(sample)
    R->>A: report(Event)
    alt video event
        A->>S: restart() or push(data)
    else audio event
        A->>N: handle(event)
    else microphone event
        A->>I: start() or stop()
    end
```

If the video falls behind (`VideoError::Full` or `Stream`), `drive` shuts the session down. After three such sessions in a row, `App` ends the program.

An error of the video ends the session or the program.

```mermaid
flowchart TD
    Error[Problem] --> Kind{Where?}
    Kind -->|"sink, closed window"| Program[End the program]
    Kind -->|"rest of the pipeline, or over 4 MiB waiting"| Session["End the session, restart the stream"]
    Session -->|"third in a row"| Program
```

Rules:

- The example application must read the credentials from file paths given on the command line or in its configuration.
- The example application must lower media to 0.2 of its loudness while speech plays or the phone holds the focus for lowered sound.
- After three sessions in a row that ended for the video, the program must end and say so. A minute of video without a failure must start the count again.

## GStreamer adapter

Each output or input owns one GStreamer pipeline. `part` builds the replaceable part from its text description.

```mermaid
classDiagram
    direction LR
    class GstDisplay {
        +new(sink, width, height)
        +with_pipeline(description, width, height)
        +pipeline()
    }
    class GstAudioOutput {
        +new(sink, rate, channels)
        +pipeline()
    }
    class GstAudioInput {
        +new(source)
        +pipeline()
    }
    class TouchTracker {
        +new(width, height)
        +handle(event)
    }
    class part {
        <<function>>
        +part(description, ends)
    }
    GstDisplay *-- TouchTracker
    GstDisplay ..> part
    GstAudioOutput ..> part
    GstAudioInput ..> part
```

Video goes into an `appsrc`. Window events come back up the same pipeline and reach the application through a bounded queue.

```mermaid
sequenceDiagram
    participant A as App
    participant D as GstDisplay
    participant G as GStreamer
    participant T as TouchTracker
    A->>D: push(data)
    D->>G: appsrc push_buffer
    G-->>D: navigation event (probe)
    D->>D: queue PointerEvent
    A->>D: poll_touch()
    D->>T: handle(event)
    T-->>D: touch samples
    D-->>A: one TouchSample
```

`GstAudioOutput` stamps each buffer with its play time, 60 ms ahead after a gap, and drops sound that would be more than 1 second ahead. `GstAudioInput` records only between `start` and `stop`.

The replaceable parts sit at the end of each output pipeline and at the start of the microphone pipeline.

```mermaid
flowchart LR
    subgraph video["Video"]
        V1["appsrc"] --> V2["h264parse"] --> V3["decoder and sink (replaceable)"]
    end
    V3 -->|pointer events| Touch["TouchTracker"] --> Samples["Touches in video pixels"]
```

```mermaid
flowchart LR
    subgraph out["Audio output, one per stream"]
        A1["appsrc"] --> A2["convert, resample, volume"] --> A3["sink (replaceable)"]
    end
    subgraph in["Microphone"]
        M1["source (replaceable)"] --> M2["convert, resample"] --> M3["appsink"]
    end
```

Rules:

- The adapter must play each stream as it arrives, also after a pause. More than one second of waiting audio must be dropped.
- More than 4 MiB of video waiting counts as a backlog.
- Each piece of video is taken as one whole picture, so that it is shown at once.
- By default the video must be decoded in software (`avdec_h264`). A hardware decoder can hold each picture until the next one arrives; `vah264dec` of GStreamer 1.24.2 did so.
- The adapter keeps what the protocol needs: the stream parser, the audio formats, the volume and the bounds.
- No call may block on the video. At most 256 window events may wait; more are dropped, and then every finger is lifted.
- A new stream must restart the pipeline and keep its window. A closed window must be noticed without video, also between sessions.
- A new session must start with no finger down. At most ten fingers are followed, with small numbers that stay while they touch. A touch that begins outside the video is ignored, and one that leaves it stays at its edge.
- Once a touchscreen is seen, the mouse pointer that follows it must not count.
- The `GStreamer` bindings must be behind a cargo feature that is off by default, so that the crate cross-compiles without `GStreamer` libraries.
- A replaceable part is a `gst-launch-1.0` description. A sink that cannot be used must be refused.

## USB adapter

The device logic uses three small traits, so that tests run without USB hardware.

```mermaid
classDiagram
    direction LR
    class Bus {
        <<trait>>
        +devices()
        +start(id, identity)
        +open(id)
        +reset(id)
    }
    class ControlIo {
        <<trait>>
        +control_in(request, index, buf)
        +control_out(request, index, data)
    }
    class BulkIn {
        <<trait>>
        +transfer(timeout)
    }
    Bus <|.. NusbBus
    ControlIo <|.. Control
    BulkIn <|.. NusbIn
    ChunkReader o-- BulkIn
```

`open_accessory` switches the phone only when no accessory is present yet. `recover_accessory` resets one before that, after a failed session.

```mermaid
sequenceDiagram
    participant A as App
    participant V as recover_accessory
    participant O as open_accessory
    participant B as NusbBus
    participant S as start_accessory
    opt after a failed session
        A->>V: recover_accessory(bus)
        V->>B: reset(accessory), then devices() until listed
    end
    A->>O: open_accessory(bus, phone, identity)
    O->>B: devices()
    opt no accessory yet
        O->>B: start(phone, identity)
        B->>S: protocol version, strings, start
    end
    loop until it opens or times out
        O->>B: open(accessory)
    end
    B-->>O: Transport
    O-->>A: Transport
```

Rules:

- If a phone is already in accessory mode, the adapter must open it without sending setup requests.
- Opening the accessory must be tried again until it succeeds or the time limit passes.

## TCP adapter and TLS

`aa_adapter_tcp::connect` returns a `Transport` whose reader and writer share one socket. The fake phone is reached this way.

`TlsClient` loads the certificate and key once. Each `connect` returns a fresh TLS state for one engine.

```mermaid
classDiagram
    direction LR
    class TlsClient {
        +new(certificate_pem, key_pem)
        +connect()
    }
    class Tls {
        <<trait>>
    }
    Tls <|.. Connection
    TlsClient ..> Connection : creates
```

The connection does not verify the certificate of the phone. See [DS-07 Credentials](architecture.md#ds-07-credentials).

Rules:

- The integrator must supply the certificate and private key through the Rust API, as PEM (text encoding) data.

## Test support

Rules:

- The fake phone must work in memory or over a connection that the caller opened. It must send video and report touches, so that the window can be tried without a phone.
- Tests must generate a temporary certificate at run time.

## Related documents

- [Architecture](architecture.md): design rules and protocol.
- [Verification](verification.md): tests and evidence.
- [Running the example](running.md).
