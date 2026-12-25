# Design

How the current code implements the [architecture](architecture.md): source files, types and the calls between them. It is for developers who change the SDK or write an adapter. Rules and protocol facts are not repeated here; see [What belongs here](architecture.md#what-belongs-here).

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [Modules](#modules)
- [Platform interfaces](#platform-interfaces)
- [Protocol core](#protocol-core)
- [Runner](#runner)
- [Example application](#example-application)
- [GStreamer adapter](#gstreamer-adapter)
- [USB adapter](#usb-adapter)
- [TCP adapter and TLS](#tcp-adapter-and-tls)
- [Traceability tool](#traceability-tool)
- [Related documents](#related-documents)

## Prerequisites

Basic Rust knowledge (traits and ownership) and the crate overview in [DS-01 Crates and dependency rule](architecture.md#ds-01-crates-and-dependency-rule).

## Assumptions

None.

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
| `xtask` | [`comments.rs`](../crates/xtask/src/comments.rs), [`main.rs`](../crates/xtask/src/main.rs) | Comment scanning; command line |
| | [`docs.rs`](../crates/xtask/src/docs.rs), [`scan.rs`](../crates/xtask/src/scan.rs), [`matrix.rs`](../crates/xtask/src/matrix.rs) | Traceability matrix |

## Platform interfaces

The traits are in `aa-platform`. Hollow arrows mean "implements".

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

## Traceability tool

`cargo xtask trace` reads the documents and the tags in the code, and writes the matrix.

```mermaid
flowchart LR
    Req["requirements.md: IDs"] --> Xtask[cargo xtask trace]
    Arch["architecture.md: DS-nn and Covers"] --> Xtask
    Code["Code: Satisfies"] --> Xtask
    Tests["Tests: Test case and Verifies"] --> Xtask
    Ver["verification.md: manual tests, evidence, milestones"] --> Xtask
    Xtask --> Matrix[traceability.md]
```

`docs.rs` reads the documents, `scan.rs` reads the tags and `matrix.rs` builds the matrix.

## Related documents

- [Architecture](architecture.md): design rules and protocol.
- [Verification](verification.md): tests and evidence.
- [Running the example](running.md).
