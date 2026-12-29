# syntax=docker/dockerfile:1

# ---------------------------------------------------------------------------
# P 4.0 (Rust) single-binary toolchain image.
#
# Bundles:
#   - `p` static Rust binary built from this workspace
#   - graphviz (optional coverage / state-machine diagram rendering)
#
# Build:   docker build -t p .
# Run:     docker run --rm -it -v "$PWD":/workspace p
# ---------------------------------------------------------------------------

FROM rust:1.88-bookworm AS build

WORKDIR /src
COPY Cargo.toml Cargo.lock rustfmt.toml ./
COPY crates ./crates

RUN cargo build --release --locked -p p-cli

FROM debian:bookworm-slim

LABEL org.opencontainers.image.title="P" \
      org.opencontainers.image.description="P 4.0 formal modeling and verification toolchain (single native Rust binary)." \
      org.opencontainers.image.source="https://github.com/p-org/P" \
      org.opencontainers.image.documentation="https://p-org.github.io/P/" \
      org.opencontainers.image.licenses="MIT"

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates graphviz \
    && rm -rf /var/lib/apt/lists/*

COPY --from=build /src/target/release/p /usr/local/bin/p

RUN p --version > /dev/null

WORKDIR /workspace
CMD ["bash"]
