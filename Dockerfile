FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build -p jtminus-cli --release --locked

FROM debian:bookworm-slim
COPY --from=build /src/target/release/jtminus /usr/local/bin/jtminus
WORKDIR /app
ENTRYPOINT ["jtminus"]
