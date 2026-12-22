# tubekeep: one image with everything it runs (docs/INSTALL.md).
#   podman build -t tubekeep .
#   podman run -v /path/to/library:/library -p 8090:8090 tubekeep
# Rebuilding the image is how yt-dlp is updated: YouTube changes often, so rebuild often (weekly is fine).

# 1. The web UI (embedded into the binary).
FROM docker.io/library/node:22-alpine AS web
WORKDIR /src/web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
COPY extension/lib.js /src/extension/lib.js
RUN npm run build

# 2. The binary: static (musl), optimised (see [profile.release] in Cargo.toml).
FROM docker.io/library/rust:1-alpine AS build
RUN apk add --no-cache musl-dev gcc make
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY --from=web /src/web/dist web/dist
RUN cargo build --release --locked -p tubekeep && cp target/release/tubekeep /tubekeep

# 3. What it runs: yt-dlp with its challenge solver (yt-dlp-ejs) from PyPI, quickjs-ng as the JavaScript
#    runtime (~1 MB, against deno's ~100 MB), ffmpeg/ffprobe; and apprise for notifications.
FROM docker.io/library/alpine:3
LABEL org.opencontainers.image.title="tubekeep" \
      org.opencontainers.image.description="A self-hosted YouTube archive and watch-later library" \
      org.opencontainers.image.source="https://github.com/alneb/tubekeep" \
      org.opencontainers.image.licenses="AGPL-3.0-or-later"
# curl-cffi: browser impersonation (--impersonate), which YouTube and its rate limits treat better than plain requests.
ARG YTDLP_SPEC="yt-dlp[default,curl-cffi]"
# The bgutil PO-token provider's yt-dlp plugin (as TubeArchivist's image has it): in a folder of its own that
# yt-dlp is pointed at only when downloads.pot_provider_url names a bgutil HTTP server. Installed beside yt-dlp
# it would try its default http://127.0.0.1:4416 on every token request, where nothing answers.
ARG BGUTIL_SPEC="bgutil-ytdlp-pot-provider"
RUN apk add --no-cache python3 ffmpeg quickjs-ng ca-certificates tzdata \
 && python3 -m venv /opt/tools \
 && /opt/tools/bin/pip install --no-cache-dir "$YTDLP_SPEC" apprise \
 && /opt/tools/bin/pip install --no-cache-dir --no-deps --target /usr/local/share/tubekeep/bgutil-plugins/bgutil "$BGUTIL_SPEC" \
 && ln -s /opt/tools/bin/apprise /usr/local/bin/ \
 && adduser -D -H -u 1000 tubekeep
COPY --from=build /tubekeep /usr/local/bin/tubekeep
# yt-dlp runs through a wrapper that prefers the updated copy in the library (TUBEKEEP_YTDLP_UPDATE).
COPY docker/yt-dlp docker/tubekeep-ytdlp-update /usr/local/bin/
# tubekeep's own yt-dlp plugin: PO tokens made by a browser running the extension (crates/tubekeep-server/src/pot.rs).
COPY docker/yt-dlp-plugins /usr/local/share/tubekeep/yt-dlp-plugins
ENV TUBEKEEP_LIBRARY=/library
USER tubekeep
VOLUME /library
EXPOSE 8090
HEALTHCHECK --interval=60s --timeout=5s CMD wget -q -O /dev/null http://127.0.0.1:8090/health || exit 1
ENTRYPOINT ["tubekeep", "--js-runtime", "quickjs:/usr/bin/qjs", "--no-fetch-solver"]
CMD ["serve", "--listen", "0.0.0.0:8090"]
