# 构建阶段
FROM rust:1-bookworm AS builder

WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src

RUN cargo build --locked --release --bin tiaotiaomao

# 运行阶段
FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /build/target/release/tiaotiaomao /usr/local/bin/tiaotiaomao

ENV TIAOTIAOMAO_BIND=0.0.0.0 \
    TIAOTIAOMAO_PORT=3000 \
    TIAOTIAOMAO_DB_PATH=/data/tiaotiaomao.db

VOLUME ["/data"]
EXPOSE 3000

ENTRYPOINT ["tiaotiaomao"]
