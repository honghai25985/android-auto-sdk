# Android Auto Receiver SDK

A portable software development kit (SDK), written in Rust, for the head-unit side of Android Auto projection. A head unit is the in-car device that shows the phone's projected screen. It is for developers who want to add a projection session to their platform through adapters.

**Status:** early development. The SDK cannot run a projection session yet. It contains code that switches a phone to accessory mode over USB, but that code has not been tested with a phone.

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
- [rustup](https://rustup.rs). It selects Rust 1.94 from `rust-toolchain.toml`, with `clippy` and `rustfmt`.

## Assumptions

The repository is a git checkout. The credential check reads tracked files through git.

## Run the quality gates

1. In the repository root, run:

   ```bash
   sh scripts/ci.sh
   ```

2. Exit status 0 means that all gates pass. On failure, fix the first reported error and run the script again.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

Based on LIVI by Lasse Heitgres (https://github.com/f-io/LIVI)

## Related documents

- [Requirements](docs/requirements.md)
- [Architecture](docs/architecture.md)
- [Verification](docs/verification.md)
- [USB setup](docs/usb-setup.md): USB access rights and the accessory mode check on Linux
- [Traceability](docs/traceability.md): generated matrix of requirements, design, code and tests
