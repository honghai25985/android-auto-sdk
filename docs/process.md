# Process

How the project is checked and traced, for developers and reviewers. The software itself is described in [Architecture](architecture.md) and [Design](design.md).

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [Process requirements](#process-requirements)
- [PS-01 Quality gates and documentation](#ps-01-quality-gates-and-documentation)
- [Automated gates](#automated-gates)
- [Release checks](#release-checks)
- [PS-02 Traceability](#ps-02-traceability)
- [Traceability tool](#traceability-tool)
- [Verification methods](#verification-methods)
- [Evidence](#evidence)
- [Related documents](#related-documents)

## Prerequisites

- For automated gates: `bash`, `git`, a C++ compiler such as `g++`, `pkg-config`, the `GStreamer` 1.22 development packages with its base, bad and libav plugins (see [Setup](setup.md#install-on-the-host)), the Rust toolchain from `rust-toolchain.toml`, the ARM64 cross linker `aarch64-linux-gnu-gcc` and [cargo-deny](https://github.com/EmbarkStudios/cargo-deny) (`cargo +nightly install --locked cargo-deny`). The first run needs network access to download dependencies.
- For release checks, in addition: a nightly Rust toolchain, `cargo-fuzz` and `cargo-semver-checks` (`cargo +nightly install --locked cargo-fuzz cargo-semver-checks`).

## Assumptions

The evidence was checked in the environment of the [verification assumptions](verification.md#assumptions).

## Process requirements

These requirements are about how the project is documented, checked and traced. P-01 to P-03 and P-05 apply from the first commit, and P-04 grows with each milestone. P-08 and P-10 apply from M1 onward to every later milestone.

| ID | Requirement | Milestone |
|---|---|---|
| <a id="p-01"></a>P-01 | Every file must have a header: purpose, responsibilities, what it does not own, dependencies, constraints. | M1 |
| <a id="p-02"></a>P-02 | Every public and internal function, type and constant must have rustdoc with parameters (units, range), return value, errors, panics and thread safety. | M1 |
| <a id="p-03"></a>P-03 | Protocol code must cite the source of each protocol fact and mark unverified facts. | M1 |
| <a id="p-04"></a>P-04 | The rustdoc site must have a main page, a getting-started guide, an adapter-writing guide with a compiling example, module overviews, and Mermaid diagrams for session states and data flow. | M7 |
| <a id="p-05"></a>P-05 | Inline comments must explain intent, ordering, invariants, protocol behavior and trade-offs, so that a reader new to the project can follow the logic. They must not restate the code. | M1 |
| <a id="p-06"></a>P-06 | `docs/traceability.md` must match its sources. | M1 |
| <a id="p-07"></a>P-07 | Design, code and tests must contain no unknown ID. | M1 |
| <a id="p-08"></a>P-08 | Every requirement of a finished milestone must have design, code, and a test or recorded evidence. | M1 |
| <a id="p-09"></a>P-09 | Every requirement ID and test case ID in the traceability matrix must be a link to its definition. | M1 |
| <a id="p-10"></a>P-10 | Sanitizers (runtime error detectors) must report no leaks or undefined behavior. | M1 |
| <a id="p-11"></a>P-11 | Every dependency must be listed with its license. | M1 |
| <a id="p-12"></a>P-12 | The SDK must build offline from the committed `Cargo.lock` with Rust **1.94**. | M1 |

## PS-01 Quality gates and documentation

Covers: P-01, P-02, P-03, P-04, P-05, I-01, I-02, I-03, P-12, Q-01, P-10, P-11

Every automated gate must be a local script. A hosted build service must run the same scripts.

```mermaid
flowchart LR
    Change[Change] --> Ci["scripts/ci.sh"] --> Commit[Commit]
    Commit --> Release["scripts/release-check.sh"] --> Done[Milestone or release]
```

[Automated gates](#automated-gates) and [Release checks](#release-checks) list what each script runs. Strong rustdoc documentation is a primary goal. Fuzzing (testing with generated input) uses `cargo-fuzz`.

## Automated gates

In this document, "CI" means the scripts of the automated gates.

Run from the repository root:

```bash
sh scripts/ci.sh
```

Exit status `0` means that all gates pass. The script stops at the first failure. It checks:

1. Tracked files contain no credentials, and the check itself passes its test.
2. Code formatting, also of `fuzz/`.
3. Lints (static checks), including missing documentation, also of `fuzz/`. Gates 3 to 5 include every cargo feature.
4. The documentation build, without warnings.
5. All tests of the workspace.
6. `docs/traceability.md` matches its sources. The sources follow the rules in [PS-02](#ps-02-traceability), contain no unknown ID and use each ID once, and finished milestones have no gap. Run `cargo xtask trace` to update the file.
7. The check of the API against the release (see [Release checks](#release-checks)) passes its own test.
8. The normal dependencies of `aa-core` are `prost` and what it needs, and the check of this passes its own test (I-04).
9. The workspace cross-compiles for ARM64 (I-03).
10. `Cargo.lock` and `fuzz/Cargo.lock` match their manifests, and the workspace builds with every feature and Rust **1.94** without network access after the dependencies are downloaded (P-12). The lock files are checked before any other cargo command.
11. Every dependency of the workspace and of `fuzz/` has a license that `deny.toml` allows, and comes from crates.io (P-11).

## Release checks

These checks are slower. Run them before a milestone is finished or a release is made, on Linux x86_64, from the repository root:

```bash
sh scripts/release-check.sh
```

Exit status `0` means that all checks pass. The script stops at the first failure. It runs:

1. All automated gates.
2. All tests under AddressSanitizer, which includes leak detection (P-10).
3. Each fuzz target (`engine_receive` and `wire_decode`) for **60 seconds**.
4. A list of every dependency with its license (P-11).
5. `scripts/check-api.sh`: `cargo semver-checks` against the latest `v*` git tag that is not a pre-release (a tag with `-`) (I-01). Without such a tag it fails, so fetch the tags first. A crate that the tag does not hold is left out of the comparison and named. A crate that the tag holds and the tree does not fails the check.

## PS-02 Traceability

Covers: P-06, P-07, P-08, P-09

`cargo xtask trace` must generate `docs/traceability.md`. The file is committed and not edited by hand.

A requirement moves through these states.

```mermaid
stateDiagram-v2
    [*] --> planned
    planned --> implemented: code names it
    implemented --> verified: a test or evidence passes
    planned --> verified: evidence alone passes
    state "partly verified" as partly
    verified --> partly: named as partly checked
```

`verified` also needs that no manual test case is open or failed, and that no evidence failed. Such a case or evidence keeps the milestone unfinished.

A requirement whose checks leave a part of its text unchecked must be named on a `Partly verified:` line of `verification.md`. The matrix then shows `partly verified` instead of `verified`. It does not keep a milestone unfinished.

Rules for the sources:

- IDs of the process start with `P`. Process requirements, design sections (`PS-nn`) and evidence are defined in this document. Process test cases (`PT-nnn`) are defined by the tags of the tests, or in this document if they are manual. All other IDs are defined outside it. A test case verifies only IDs of its own group. The matrix lists the two groups apart.
- The matrix must be built from `requirements.md`, the `DS-nn` headings and `Covers:` lines of `architecture.md`, `verification.md`, this document and the tags in code and tests.
- A tag starts a doc line. A list is on one line and has no empty entry. A table row starts with `|`.
- A test function has no `Satisfies:` line, and a tagged test has no `ignore` or `cfg`. Test case IDs are unique and never reused, and so are requirement IDs.
- Text in a comment that looks like a tag but is not read as one is an error.
- A package manifest must have a `name = "..."` line, in double quotes, under a line that is exactly `[package]`, or the trace fails. A package without a manifest is listed under its directory name.
- All `.rs` files under `crates/` and `fuzz/` are read, except build output. Fenced examples and HTML comments are ignored.
- Results are `pass`, `fail` or `not run`. Evidence counts only if every row of the requirement has `pass`.

The matrix has the columns Requirement, Design, Code, Test case or evidence, and Status. Code and test links point to the file and line of the Rust item. The link text is the item path, such as `aa_core::Engine::receive`; it starts with the package name from the manifest.

## Traceability tool

`cargo xtask trace` reads the documents and the tags in the code, and writes the matrix. It is the developer crate `xtask`, which no crate of the SDK depends on.

```mermaid
flowchart LR
    Req["requirements.md and process.md: IDs"] --> Xtask[cargo xtask trace]
    Arch["architecture.md and process.md: DS-nn, PS-nn, Covers"] --> Xtask
    Code["Code: Satisfies"] --> Xtask
    Tests["Tests: Test case and Verifies"] --> Xtask
    Ver["verification.md and process.md: manual tests, evidence, milestones"] --> Xtask
    Xtask --> Matrix[traceability.md]
```

| File | Content |
|---|---|
| [`docs.rs`](../crates/xtask/src/docs.rs) | Reads the documents |
| [`scan.rs`](../crates/xtask/src/scan.rs) | Reads the tags |
| [`comments.rs`](../crates/xtask/src/comments.rs) | Tracks fenced examples and finds comment text that looks like a tag |
| [`matrix.rs`](../crates/xtask/src/matrix.rs) | Builds the matrix |
| [`main.rs`](../crates/xtask/src/main.rs) | Command line |

## Verification methods

This table states how each process requirement must be checked.

| Method | Requirements |
|---|---|
| Unit test | P-09 (test of the matrix generator) |
| Review | P-01, P-02 (content of each item), P-03, P-05 |
| CI job | P-02 (`missing_docs` and `clippy::missing_docs_in_private_items`), P-04 (builds the site and the example), P-06 (regenerates the matrix and fails on a difference), P-07, P-08, P-10, P-11, P-12 |

## Evidence

`Result` is `pass`, `fail` or `not run`. The rows were checked on 2026-12-25. "Review" means reading the files, not a tool result.

| ID | Evidence | Result |
|---|---|---|
| P-01 | Review of the headers of all Rust, shell and TOML files: each states identity, purpose, responsibilities, what it does not own, dependencies (or none) and, where relevant, constraints. Not covered: Markdown documents, `LICENSE` and generated files. | pass |
| P-02 | `scripts/ci.sh` rejects a missing rustdoc comment in the workspace crates, including tests, and in `fuzz/`. This lint does not cover trait implementation methods or documentation examples; those were searched and reviewed by hand. Content was reviewed in the SDK crates, `aa-example`, the tests, the fuzz targets and `xtask`: parameters, results, errors and panics are described where they apply; thread safety is not repeated where the types imply it. | pass |
| P-03 | Review of the protocol facts in `aa-adapter-usb`: AOA values cite the AOA documentation, two identification strings cite their source project with its revision, and unverified behavior is marked. Review of `aa_core::wire`: the frame layout, flag values, frame size cap and message ID size are cited by revision in the module header, and marked unverified, as are the session start, discovery, channel, ping and goodbye values in `engine.rs` and the session protocol of the design, the field numbers in `messages.rs`, the service values in `engine/services.rs`, `engine/controls.rs`, `engine/audio.rs` and `config.rs` and the service protocol of the design, the timeouts, ping times and goodbye wait in `liveness.rs` and the version request test vector in `crates/aa-core/tests/wire.rs`. Review of `aa-fake-phone`: its protocol values cite their sources by revision, and are marked unverified. Review of `aa-tls`: the TLS role, version and the unverified phone cite their sources and are marked unverified. Review of `aa-example`: the pixel density given to the phone cites its source with its file and revision and is marked unverified. No other crate has protocol facts. | pass |
| P-05 | Review of all Rust sources (SDK crates, `aa-example`, tests, fuzz targets, `xtask`) and the shell scripts, for comments that restate the code and for places that lack a reason; no such place remains open. | pass |
| P-06 | `cargo xtask trace --check`, part of `scripts/ci.sh`, passed. | pass |
| P-10 | `scripts/release-check.sh`: all workspace tests, including documentation tests, passed under AddressSanitizer with leak detection on the nightly toolchain, and **60 s** fuzz runs of `engine_receive` and `wire_decode` found no error. Scope: AddressSanitizer finds memory errors and leaks, not every kind of undefined behavior. No other sanitizer and no Miri ran, the standard library was not instrumented, and no test used a USB device. The workspace forbids `unsafe` code; dependencies contain some. | pass |
| P-11 | `scripts/release-check.sh`: `cargo deny check licenses sources` passed and `cargo deny list` listed the license of every dependency, for the workspace and `fuzz/`. | pass |
| P-12 | `cargo +1.94 build --workspace --all-features --offline --locked` into an empty target directory, after `cargo fetch --locked`. The network stayed connected; `--offline` stops cargo from using it. | pass |

## Related documents

- [Requirements](requirements.md)
- [Verification](verification.md): tests and evidence of the software.
- [Traceability matrix](traceability.md)
