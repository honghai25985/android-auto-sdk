# Android Auto Receiver SDK

A portable software development kit (SDK), written in Rust, for the head-unit side of Android Auto projection. A head unit is the in-car device that shows the phone's projected screen. It is for developers who want to add a projection session to their platform through adapters.

**Status:** early development. The SDK has not shown a projection of a real phone yet. Its core handles the video, touch and sensor channels, and offers audio that it drops, so there is no sound. Video and touch are tested against the fake phone, sensors only against hand-written bytes, and a real phone has not opened any of these channels yet: in one run without the audio services it went silent after service discovery. It runs a session up to service discovery and reconnects after failures, tested against a fake phone and, with a certificate it trusts, against one real phone over USB, including after a physical USB unplug and replug. To try it, see [Running the example application](docs/running.md).

> [!IMPORTANT]
> - This project is **unofficial and uncertified**. It is not affiliated with or endorsed by Google.
> - **No credentials are provided.** You must supply your own certificate and private key.
> - It is for **internal testing only**.

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [Build and test](#build-and-test)
- [License](#license)
- [Related documents](#related-documents)

## Prerequisites

A host that is set up with the [setup guide](docs/setup.md): either a Docker image or a direct installation on Ubuntu 26.04.

## Assumptions

The commands in this document run on Linux x86_64. See the [setup guide](docs/setup.md#assumptions) for the tested versions.

## Build and test

Run these commands in the repository root, on the host or in the [development container](docs/setup.md#use-the-docker-image). None of them needs a phone.

1. Build the workspace:

   ```bash
   cargo build --workspace
   ```

2. Run the tests:

   ```bash
   cargo test --workspace
   ```

3. Run all quality gates (automated checks that must all pass), which include the tests, lints and the ARM64 cross build:

   ```bash
   sh scripts/ci.sh
   ```

Each command ends with exit status 0 on success. On failure, fix the first reported error and run the command again.

For the slower checks of a milestone or release, see [Release checks](docs/verification.md#release-checks).

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).

Based on LIVI by Lasse Heitgres (https://github.com/f-io/LIVI)

## Related documents

- [Setup guide](docs/setup.md): development image and host installation
- [Requirements](docs/requirements.md)
- [Architecture](docs/architecture.md)
- [Verification](docs/verification.md)
- [Running the example application](docs/running.md): the `run` command and the fake phone
- [USB setup](docs/usb-setup.md): USB access rights and the accessory mode check on Linux
- [Traceability](docs/traceability.md): generated matrix of requirements, design, code and tests
