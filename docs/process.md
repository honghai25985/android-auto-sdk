# Process

How the project is checked and traced, for developers and reviewers. The software itself is described in [Architecture](architecture.md) and [Design](design.md).

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [DS-05 Quality gates and documentation](#ds-05-quality-gates-and-documentation)
- [DS-06 Traceability](#ds-06-traceability)
- [Traceability tool](#traceability-tool)
- [Related documents](#related-documents)

## Prerequisites

The tools of the [setup guide](setup.md).

## Assumptions

None.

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

- The matrix must be built from `requirements.md`, the `DS-nn` headings and `Covers:` lines of `architecture.md` and this document, `verification.md` and the tags in code and tests.
- A tag starts a doc line. A list is on one line and has no empty entry. A table row starts with `|`.
- A test function has no `Satisfies:` line, and a tagged test has no `ignore` or `cfg`. Test case IDs are unique and never reused, and so are requirement IDs.
- Text in a comment that looks like a tag but is not read as one is an error.
- All `.rs` files under `crates/` and `fuzz/` are read, except build output. Fenced examples and HTML comments are ignored.
- Results are `pass`, `fail` or `not run`. Evidence counts only if every row of the requirement has `pass`.

The matrix has the columns Requirement, Design, Code, Test case or evidence, and Status. Code and test links point to the file and line of the Rust item. The link text is the item path, such as `aa_core::Engine::receive`.

## Traceability tool

`cargo xtask trace` reads the documents and the tags in the code, and writes the matrix.

```mermaid
flowchart LR
    Req["requirements.md: IDs"] --> Xtask[cargo xtask trace]
    Arch["architecture.md and process.md: DS-nn and Covers"] --> Xtask
    Code["Code: Satisfies"] --> Xtask
    Tests["Tests: Test case and Verifies"] --> Xtask
    Ver["verification.md: manual tests, evidence, milestones"] --> Xtask
    Xtask --> Matrix[traceability.md]
```

| File | Content |
|---|---|
| [`docs.rs`](../crates/xtask/src/docs.rs) | Reads the documents |
| [`scan.rs`](../crates/xtask/src/scan.rs) | Reads the tags |
| [`comments.rs`](../crates/xtask/src/comments.rs) | Tracks fenced examples and finds comment text that looks like a tag |
| [`matrix.rs`](../crates/xtask/src/matrix.rs) | Builds the matrix |
| [`main.rs`](../crates/xtask/src/main.rs) | Command line |

## Related documents

- [Requirements](requirements.md)
- [Verification](verification.md): tests and evidence.
- [Traceability matrix](traceability.md)
