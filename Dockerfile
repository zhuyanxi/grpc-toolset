FROM --platform=linux/amd64 rust:latest AS builder

WORKDIR /usr/src/app
COPY . .

# build release
RUN cargo build --release

# use scratch to export binary
FROM scratch AS exporter
# use command: `docker build --platform linux/amd64 --output type=local,dest=./dist .` to copy out the binary
COPY --from=builder /usr/src/app/target/release/grpc-toolset /