# Project: Android Auto Receiver SDK

## Scope

- Build a portable head-unit SDK, not an IVI application.
- Hobby project, not a product; unofficial and uncertified. License: GPL-3.0-or-later.
- Use Rust and Cargo with a semantically versioned Rust API; no C or C++ API.
- Minimum Rust version 1.94; keep the build compatible with Yocto wrynose and scarthgap (scarthgap uses the meta-lts-mixins `scarthgap/rust` layer).
- Start with wired AOA; validate on Linux x86_64 and Raspberry Pi 4B.

## Rules

- Read relevant requirements and architecture documents only when needed.
- Keep the protocol core OS-, SoC-, transport- and GUI-independent; it forbids `unsafe`.
- Keep OS and board code in adapter crates and example applications.
- Isolate USB, networking, multimedia, input and vehicle services behind platform traits.
- Keep decoding, rendering and hardware-specific policies outside the core.
- Prefer standard libraries, minimal dependencies and simple designs.
- Validate external data; bound resource usage and handle disconnects, timeouts and cleanup.
- Never invent protocol details, bypass authentication or embed credentials.
- Never commit or ship certificates or private keys; the integrator supplies them at run time.
- Protocol sources: public AOA documentation and GPL-3.0 projects. Record the source of each protocol fact and mark unverified ones.
- Review third-party licenses before reuse; keep copyright notices and required attribution.
- Do not copy documents or code comments from other open-source projects; write them in your own words and cite the source.
- Make focused changes; preserve public APIs and existing conventions.
- Use English, concise documentation and Mermaid for architecture diagrams.
- rustdoc on every file, function, type and constant, public and internal; warnings are errors.
- Comment code well: explain intent, invariants, protocol behavior and trade-offs for a newcomer; never restate code.
- Keep requirement, design, code and test traceable: `Satisfies: ID` in code; `Test case: TC-nnn` and `Verifies: ID` in tests.
  `docs/traceability.md` must be generated, never edited by hand.

## Verification

- Add or update tests and affected documentation with each change.
- Test protocol logic independently using mocks; verify integration on target hardware.
- Run relevant builds, tests and static checks before completion.
- Report failures, unverified assumptions and remaining risks.
