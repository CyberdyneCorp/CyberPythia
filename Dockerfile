# The Mnemosyne server with the web app embedded. Build from the repository root:
#
#   docker build -t mnemosyne:dev .
#
# Dependencies are compiled in a layer of their own that depends on the manifests only.
# The Rust version is that of mnemosyne-server/rust-toolchain.toml.

FROM --platform=$BUILDPLATFORM docker.io/library/node:22-alpine@sha256:83d923b3c7447fd998cbada9d918d67f64efc7375a104f4ce681f0e8cd496400 AS web
WORKDIR /src/mnemosyne-web
COPY mnemosyne-web/package.json mnemosyne-web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY mnemosyne-web ./
RUN npm run build

FROM docker.io/library/rust:1.100.0-trixie@sha256:e84068000361bf3d4a5ba2b7647f62893528b1eb9f847d7a23b493f5ce8ea254 AS chef
WORKDIR /src/mnemosyne-server
ENV CARGO_INCREMENTAL=0 CARGO_TERM_COLOR=never
ARG TARGETARCH
# Checksums from the release's sha256.sum.
ARG CARGO_CHEF_VERSION=0.1.78
RUN set -eu; \
    case "$TARGETARCH" in \
      amd64) arch=x86_64; sum=aca691abfbfbbe00d482e0ed2249eec3091b65e96a0ce92947fb5b254d48b16d ;; \
      arm64) arch=aarch64; sum=cd59b90fce5fa84c4189648fec33404ec5491791eebdb812df5e7fca8336408d ;; \
      *) echo "no cargo-chef checksum for architecture '$TARGETARCH'" >&2; exit 1 ;; \
    esac; \
    name="cargo-chef-$arch-unknown-linux-musl"; \
    curl -fsSL -o /tmp/chef.tar.xz \
      "https://github.com/LukeMathWalker/cargo-chef/releases/download/v$CARGO_CHEF_VERSION/$name.tar.xz"; \
    echo "$sum  /tmp/chef.tar.xz" | sha256sum -c -; \
    tar -xJf /tmp/chef.tar.xz -C /tmp; \
    install -m 0755 "/tmp/$name/cargo-chef" /usr/local/cargo/bin/cargo-chef; \
    rm -rf /tmp/chef.tar.xz "/tmp/$name"

FROM chef AS planner
COPY mnemosyne-server ./
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS builder
COPY --from=planner /src/mnemosyne-server/recipe.json recipe.json
RUN cargo chef cook --release --locked --bin mnemosyne --recipe-path recipe.json
COPY mnemosyne-server ./
COPY --from=web /src/mnemosyne-web/build ../mnemosyne-web/build
RUN cargo build --release --locked --bin mnemosyne

FROM gcr.io/distroless/cc-debian13:nonroot@sha256:46bae1955087b0be4992274c775bbc94896c664fad4a45c0ab0cbbb6d4cf47ea
LABEL org.opencontainers.image.title="mnemosyne" \
      org.opencontainers.image.source="https://github.com/CyberdyneCorp/CyberPythia"
COPY --from=builder /src/mnemosyne-server/target/release/mnemosyne /usr/local/bin/mnemosyne
USER 65532:65532
EXPOSE 8000 8100 3000
HEALTHCHECK --interval=15s --timeout=5s --start-period=20s --retries=5 \
    CMD ["/usr/local/bin/mnemosyne", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/mnemosyne"]
CMD ["serve"]
