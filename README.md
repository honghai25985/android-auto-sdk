# Android Auto Receiver SDK

A portable software development kit (SDK), written in Rust, for the head-unit side of Android Auto projection. A head unit is the in-car device that shows the phone's projected screen. It is for developers who want to add a projection session to their platform through adapters.

**Status:** early development. The SDK cannot run a projection session yet. It contains code that switches a phone to accessory mode over USB, and it has been run with one phone model. No bulk data has been exchanged with a phone yet.

> [!IMPORTANT]
> - This project is **unofficial and uncertified**. It is not affiliated with or endorsed by Google.
> - **No credentials are provided.** You must supply your own certificate and private key.
> - It is for **internal testing only**.

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [Run the quality gates](#run-the-quality-gates)
- [License](#license)
- [Related documents](#related-documents)

## Prerequisites

- Linux x86_64 with `bash` and `git`.
- [rustup](https://rustup.rs). It selects Rust 1.94 from `rust-toolchain.toml`, with `clippy`, `rustfmt` and the ARM64 target.
- The ARM64 cross linker `aarch64-linux-gnu-gcc` (Debian package `gcc-aarch64-linux-gnu`).
- [cargo-deny](https://github.com/EmbarkStudios/cargo-deny): `cargo +nightly install --locked cargo-deny`.
- A nightly toolchain to install cargo-deny, which needs a newer Rust than 1.94: `rustup toolchain install nightly`.
- Network access for the first run, to download dependencies.

## Assumptions

The repository is a git checkout. The credential check reads tracked files through git.

## Run the quality gates

1. In the repository root, run:

   ```bash
   sh scripts/ci.sh
   ```

2. Exit status 0 means that all gates pass. On failure, fix the first reported error and run the script again.

The repository has no `.gitignore`. If you contribute, keep `target/`, private keys and certificates out of your commits.

For the slower checks of a milestone or release, see [Release checks](docs/verification.md#release-checks).

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

Based on LIVI by Lasse Heitgres (https://github.com/f-io/LIVI)

## Related documents

- [Requirements](docs/requirements.md)
- [Architecture](docs/architecture.md)
- [Verification](docs/verification.md)
- [USB setup](docs/usb-setup.md): USB access rights and the accessory mode check on Linux
- [Traceability](docs/traceability.md): generated matrix of requirements, design, code and tests
