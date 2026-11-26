FROM rust:1.100-bookworm AS build
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY migrations ./migrations
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* && useradd --uid 10001 --create-home coffee
WORKDIR /app
COPY --from=build /app/target/release/coffee-chat /usr/local/bin/coffee-chat
COPY static ./static
RUN mkdir data && chown coffee:coffee data && chmod 700 data
USER coffee
ENV BIND=0.0.0.0:3000
EXPOSE 3000
VOLUME ["/app/data"]
CMD ["coffee-chat"]
