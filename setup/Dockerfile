# Purpose:      Development image that builds and tests the SDK.
# Responsibilities: Ubuntu 26.04 packages, the toolchain of
#               rust-toolchain.toml and cargo-deny.
# Does not own: the source code, which is mounted at /work, or the tools of the
#               release checks.
# Dependencies: the ubuntu:26.04 image, crates.io and the rustup download site.
# Consumer:     docker build, with the repository root as the context.
# Constraints:  holds no credential; run it with the user ID that owns the
#               mounted checkout, or Git refuses to read it.
# Schema:       https://docs.docker.com/reference/dockerfile/

FROM ubuntu:26.04

# libc6-dev-arm64-cross is what the ARM64 compiler needs to build C code.
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      build-essential ca-certificates gcc-aarch64-linux-gnu git \
      libc6-dev-arm64-cross rustup \
 && rm -rf /var/lib/apt/lists/*

# The container runs as any user ID. Such a user has no home directory and must
# be able to write the toolchain and cargo directories (see chmod below).
ENV RUSTUP_HOME=/opt/rustup \
    CARGO_HOME=/opt/cargo \
    PATH=/opt/cargo/bin:$PATH \
    HOME=/tmp

# The first cargo command in a directory with the file installs that toolchain.
COPY rust-toolchain.toml /tmp/toolchain/
WORKDIR /tmp/toolchain
# The minimal profile leaves out the offline documentation. Permissions are set
# in the layer that writes the files, or the image would hold them twice.
RUN rustup set profile minimal \
 && cargo --version \
 && chmod -R a+rwX "$RUSTUP_HOME"

# cargo-deny needs a newer Rust than the pinned one; the newer one is removed
# again. 0.22.3 is the version recorded in docs/verification.md.
RUN rustup toolchain install stable --profile minimal \
 && CARGO_TARGET_DIR=/tmp/build cargo +stable install --locked cargo-deny@0.22.3 \
 && rustup toolchain uninstall stable \
 && rm -rf /tmp/build /tmp/toolchain "$CARGO_HOME/registry" \
 && chmod -R a+rwX "$CARGO_HOME"

# Kept apart from the host's build output, which uses other system libraries.
ENV CARGO_TARGET_DIR=/work/target/docker

WORKDIR /work
CMD ["sh", "scripts/ci.sh"]
