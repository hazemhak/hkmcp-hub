# syntax=docker/dockerfile:1
# Builds for amd64 and arm64 without emulation:
#   docker buildx build --platform linux/amd64,linux/arm64 -t hkmcp-hub .

FROM --platform=$BUILDPLATFORM node:24-bookworm-slim AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM --platform=$BUILDPLATFORM rust:1-bookworm AS program
RUN apt-get update && apt-get install -y --no-install-recommends python3-pip \
  && pip install --break-system-packages --no-cache-dir ziglang==0.15.1 \
  && cargo install --locked cargo-zigbuild
WORKDIR /src
COPY Cargo.toml Cargo.lock build.rs ./
COPY src/ src/
COPY protocol/ protocol/
COPY agent/ agent/
# Holds the computer use agent in releases. A plain checkout has only a note there.
COPY agent-dist/ agent-dist/
COPY migrations/ migrations/
COPY packaging/ packaging/
COPY tests/ tests/
COPY --from=web /src/web/dist web/dist
ARG TARGETARCH
ARG HKMCP_UPDATE_PUBKEY
RUN case "$TARGETARCH" in arm64) t=aarch64 ;; *) t=x86_64 ;; esac \
  && rustup target add "$t-unknown-linux-gnu" \
  && cargo zigbuild --release --locked --target "$t-unknown-linux-gnu.2.31" --bin hkmcp-hub \
  && cp "target/$t-unknown-linux-gnu/release/hkmcp-hub" /hkmcp-hub

FROM ghcr.io/astral-sh/uv:0.9 AS uv

# Node.js and uv are here for MCP servers that come from npm and PyPI. The hub itself needs neither.
FROM node:24-bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tini && rm -rf /var/lib/apt/lists/* \
  && groupadd --system --gid 10001 hkmcp && useradd --system --uid 10001 --gid hkmcp --home-dir /data --shell /usr/sbin/nologin hkmcp \
  && install -d -o hkmcp -g hkmcp -m 700 /data
COPY --from=uv /uv /uvx /usr/local/bin/
COPY --from=program /hkmcp-hub /usr/local/bin/hkmcp-hub
ENV HKMCP_DATA_DIR=/data HKMCP_DOCKER=1 HOME=/data
USER hkmcp
WORKDIR /data
VOLUME /data
EXPOSE 8030
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s CMD ["hkmcp-hub", "healthcheck"]
# tini collects finished child processes of the MCP servers.
ENTRYPOINT ["/usr/bin/tini", "--", "hkmcp-hub"]
CMD ["run"]
