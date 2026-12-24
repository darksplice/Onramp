# Ubuntu 22.04 is the oldest system the Linux build promises to work on. The Windows compiler is only for trying things here.
FROM docker.io/library/ubuntu:22.04
ENV RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo PATH=/usr/local/cargo/bin:$PATH
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl gcc gcc-mingw-w64-x86-64 libc6-dev python3 && rm -rf /var/lib/apt/lists/* \
 && curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --component clippy --target x86_64-pc-windows-gnu
WORKDIR /src
