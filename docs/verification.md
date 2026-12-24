# Verification

This document describes how the requirements are checked and records the results. It is for developers, testers and reviewers.

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [Strategy](#strategy)
- [Automated gates](#automated-gates)
- [Verification methods](#verification-methods)
- [Evidence](#evidence)
- [Manual test cases](#manual-test-cases)
- [Milestone status](#milestone-status)
- [Related documents](#related-documents)

## Prerequisites

- For automated gates: `bash`, `git` and the Rust toolchain from `rust-toolchain.toml`.
- For real-phone checks: an Android phone with Android Auto and a USB data cable, and a certificate and private key that the developer supplies for internal testing. A Raspberry Pi 4B is needed from M5.

## Assumptions

None.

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
3. Lints (static checks), including missing documentation.
4. The documentation build, without warnings.
5. All tests of the workspace.
6. `docs/traceability.md` matches its sources. The sources follow the rules in [DS-06](architecture.md#ds-06-traceability), contain no unknown ID and use each ID once, and finished milestones have no gap. Run `cargo xtask trace` to update the file.
7. `aa-core` has no normal dependency on another crate (I-04).

## Verification methods

This table states how each requirement must be checked. It is a plan, not a result.

| Method | Requirements |
|---|---|
| Unit test | F-02, F-03, F-04, F-06, F-09, F-10, F-14, F-15, Q-01, Q-02, Q-04, R-04 (test of the matrix generator) |
| Integration test | F-01, F-02, F-05, F-07 to F-16; I-05 (used by tests) |
| Real phone | F-01 |
| Fuzz test | F-03, Q-01 |
| Review | D-01, D-02 (content of each item), D-03, D-05, I-02 (with rustdoc), Q-04 |
| CI job | D-02 (`missing_docs` and `clippy::missing_docs_in_private_items`), D-04 (builds the site and the example), I-01 (`cargo-semver-checks`), I-03, I-04 (dependency check), I-06, Q-03, Q-05, R-01 (regenerates the matrix and fails on a difference), R-02, R-03 |
| Developer build | I-07 (Yocto builds on both releases) |
| Measurement | T-01 to T-07 |
| To be defined | F-17 |

The Q-01 status covers only the buffered input length. It does not cover identifier, type or state checks.

The F-02 status covers TCP over loopback, and the byte stream logic for received USB bulk data against a mock. It does not cover writing over USB, real USB transfers or a real phone.

The F-01 status covers the AOA setup requests and the discovery and reconnection logic against mocks only. It does not cover access to real USB devices or a real phone.

## Evidence

Record here the evidence for requirements checked by review, CI job, developer build or measurement. `Result` is `pass`, `fail` or `not run`. No evidence is recorded yet.

| ID | Evidence | Result |
|---|---|---|

## Manual test cases

| ID | Test case | Verifies | Result |
|---|---|---|---|
| <a id="tc-900"></a>TC-900 | Connect a real phone over USB and run Android Open Accessory (AOA) setup. The phone enters accessory mode. | F-01 | not run |

## Milestone status

A milestone is listed here after each of its requirements meets these conditions: design, and either code with a test or recorded evidence; no manual test case is open or failed, and no evidence has failed.

Finished milestones: none

## Related documents

- [Requirements](requirements.md)
- [Architecture](architecture.md)
- [USB setup](usb-setup.md)
