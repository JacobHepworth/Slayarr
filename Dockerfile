FROM rust:1-bookworm AS builder
# Without it every query takes one lock to count memory, and lists worked out on several cores wait for each other.
# The second one gives every connection a page cache of its own, where they would otherwise share one and its lock.
ENV LIBSQLITE3_FLAGS="-DSQLITE_DEFAULT_MEMSTATUS=0 -USQLITE_ENABLE_MEMORY_MANAGEMENT"
WORKDIR /build
RUN apt-get update && apt-get install -y --no-install-recommends libsqlite3-dev pkg-config && rm -rf /var/lib/apt/lists/*
COPY Cargo.toml Cargo.lock ./
# Build the dependencies on their own first, so that a source change doesn't rebuild them.
RUN mkdir src && echo 'fn main() {}' > src/main.rs && cargo build --release --locked && rm -r src
COPY src ./src
RUN touch src/main.rs && cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends curl ffmpeg libsqlite3-0 ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY LICENSE /usr/share/doc/slayarr/LICENSE
COPY --from=builder /build/target/release/slayarr /usr/local/bin/slayarr
ENV SLAYARR_BIND=0.0.0.0
ENV SLAYARR_PORT=7879
VOLUME ["/app", "/app/media", "/app/inbox"]
EXPOSE 7879
CMD ["slayarr"]
