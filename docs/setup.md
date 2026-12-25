# Development setup

This guide prepares a computer to build and test the Android Auto Receiver SDK. It is for developers. Use the Docker image, or install the tools on the host.

## Table of Contents

- [Prerequisites](#prerequisites)
- [Assumptions](#assumptions)
- [Use the Docker image](#use-the-docker-image)
- [Install on the host](#install-on-the-host)
- [Related documents](#related-documents)

## Prerequisites

- An x86_64 computer with network access.
- For the image: [Docker](https://docs.docker.com/engine/install/), an account that may run `docker`, and Git.
- For a host installation: **Ubuntu 26.04** and an account that can use `sudo`.

## Assumptions

- The image was built from `debian:13` and used with Docker 29.10.2 on a Debian-based distribution.
- The host installation steps ran in an `ubuntu:26.04` container (**Ubuntu 26.04.1**) as `root`, without `sudo`, on a copy of the repository instead of a clone from GitHub. The versions were `rustup` 1.27.1, Rust **1.94.1**, `cargo-deny` 0.22.3, `aarch64-linux-gnu-gcc` 15.2.0 and GStreamer 1.28.2. Git in that container needed `safe.directory` for the copied repository, because another user owned it. The video window was not opened there.

## Use the Docker image

The image, based on Debian 13, holds the tools. The source code stays on your computer and is mounted into the container.

1. Clone the repository and enter it. Run the next commands in this directory.

   ```bash
   git clone https://github.com/honghai25985/android-auto-sdk.git
   cd android-auto-sdk
   ```

2. Build the image. The first build downloads the toolchain and compiles `cargo-deny`, so it takes several minutes.

   ```bash
   docker build -f setup/Dockerfile -t aa-sdk-dev .
   ```

3. Run all quality gates (automated checks that must all pass):

   ```bash
   docker run --rm --user "$(id -u):$(id -g)" -v "$PWD":/work aa-sdk-dev
   ```

   The command ends with exit status `0`. It writes build output to `target/docker/`. Keep `--user`: Git in the container refuses a directory that another user owns. Each run needs network access, because it downloads the dependencies again.

Build the image again after `rust-toolchain.toml` changes.

To run another command, add it at the end, for example `aa-sdk-dev cargo test --workspace`. For a shell, add `-it` before the image name and end with `aa-sdk-dev bash`.

Run the container from a clone, not from a Git worktree: the credential check needs the repository data, which a worktree keeps elsewhere.

The image does not hold the tools of the [release checks](process.md#release-checks).

## Install on the host

1. Install the system packages: Git, the host compiler, the ARM64 cross compiler (it builds ARM64 programs on the x86_64 host), GStreamer (the media framework of the video window) and [rustup](https://rustup.rs), the Rust toolchain manager.

   ```bash
   sudo apt update
   sudo apt install git build-essential gcc-aarch64-linux-gnu libc6-dev-arm64-cross rustup
   sudo apt install pkg-config libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
     gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-plugins-bad gstreamer1.0-libav gstreamer1.0-x gstreamer1.0-alsa
   ```

2. Clone the repository and enter it. Run the next commands in this directory.

   ```bash
   git clone https://github.com/honghai25985/android-auto-sdk.git
   cd android-auto-sdk
   ```

3. Install the pinned toolchain. `rust-toolchain.toml` selects Rust **1.94** with `clippy`, `rustfmt` and the ARM64 target, and the first `cargo` command downloads them.

   ```bash
   cargo --version
   ```

   The command prints a **1.94** version.

4. Install [cargo-deny](https://github.com/EmbarkStudios/cargo-deny), which checks dependency licenses. It needs a newer Rust than **1.94**, so it is built with a nightly toolchain.

   ```bash
   rustup toolchain install nightly --profile minimal
   cargo +nightly install --locked cargo-deny@0.22.3
   export PATH="$HOME/.cargo/bin:$PATH"
   cargo deny --version
   ```

   The last command prints the `cargo-deny` version. The `export` line lasts for one terminal: add it to `~/.profile` to keep it.

5. Check the setup with all quality gates:

   ```bash
   sh scripts/ci.sh
   ```

   The command ends with exit status `0`. On failure, fix the first reported error and run it again.

## Related documents

- [Project overview](../README.md)
- [Verification](verification.md)
- [USB setup](usb-setup.md): USB access rights for a phone
