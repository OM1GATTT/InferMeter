# syntax=docker/dockerfile:1
FROM --platform=$BUILDPLATFORM node:22.18.0-bookworm-slim AS frontend
WORKDIR /build
COPY package.json package-lock.json ./
RUN npm ci
COPY index.html tsconfig.json vite.config.ts ./
COPY src ./src
COPY assets/brand ./assets/brand
RUN npm run build

FROM rust:1.100.1-trixie AS backend
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY .cargo ./.cargo
COPY crates ./crates
COPY src-tauri/Cargo.toml src-tauri/build.rs ./src-tauri/
COPY src-tauri/src/main.rs ./src-tauri/src/main.rs
RUN cargo build --locked --release -p infermeter-server \
    && install -Dm755 target/release/infermeter-server /out/infermeter-server \
    && duckdb="$(find target -type f -name libduckdb.so -print -quit)" \
    && test -n "$duckdb" && install -Dm755 "$duckdb" /out/libduckdb.so

FROM debian:trixie-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl libstdc++6 \
    && rm -rf /var/lib/apt/lists/* \
    && install -d -o 10001 -g 10001 /data
COPY --from=backend /out/libduckdb.so /usr/local/lib/libduckdb.so
COPY --from=backend /out/infermeter-server /usr/local/bin/infermeter-server
RUN ldconfig && ldd /usr/local/bin/infermeter-server > /tmp/infermeter-links \
    && cat /tmp/infermeter-links && grep -F 'libduckdb.so => /usr/local/lib/libduckdb.so' /tmp/infermeter-links \
    && ! grep -q 'not found' /tmp/infermeter-links && rm /tmp/infermeter-links
COPY --from=frontend /build/dist /opt/infermeter/web
ENV INFERMETER_DATA_DIR=/data \
    INFERMETER_WEB_DIR=/opt/infermeter/web \
    INFERMETER_MANAGEMENT_BIND=0.0.0.0:8750
USER 10001:10001
VOLUME ["/data"]
EXPOSE 8750 8765
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s CMD ["curl", "-fsS", "http://127.0.0.1:8750/readyz"]
ENTRYPOINT ["/usr/local/bin/infermeter-server"]
