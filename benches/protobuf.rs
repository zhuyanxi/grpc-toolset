#![allow(dead_code, unused_imports)]

#[path = "../src/i18n.rs"]
mod i18n;
#[path = "../src/pb/mod.rs"]
mod pb;

use std::env;

use base64::Engine as _;
use criterion::{BenchmarkId, Criterion, Throughput, black_box, criterion_group, criterion_main};

use i18n::Language;
use pb::{codec, schema, wire};

const BENCH_PROTO: &str = r#"syntax = "proto3";
package bench;
message Blob {
  bytes payload = 1;
}
"#;
const MESSAGE_NAME: &str = "bench.Blob";
const KIB: usize = 1024;
const MIB: usize = 1024 * KIB;

fn benchmark_sizes() -> Vec<usize> {
    let mut sizes = vec![64 * KIB, MIB, 8 * MIB];

    if env::var_os("GRPC_TOOLSET_BENCH_LARGE").is_some() {
        sizes.extend([32 * MIB, 128 * MIB, 256 * MIB]);
    }

    sizes
}

fn compile_schema() -> schema::Schema {
    schema::compile(BENCH_PROTO, "bench.proto", Language::English)
        .expect("benchmark schema should compile")
}

fn payload(size: usize) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(size + 1 + 10);
    bytes.push(0x0a);
    write_varint(size as u64, &mut bytes);
    bytes.extend(std::iter::repeat_n(0x5a, size));
    bytes
}

fn json_payload(size: usize) -> String {
    let bytes = vec![0x5a; size];
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!(r#"{{"payload":"{encoded}"}}"#)
}

fn write_varint(mut value: u64, output: &mut Vec<u8>) {
    while value >= 0x80 {
        output.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    output.push(value as u8);
}

fn schema_decode(c: &mut Criterion) {
    let schema = compile_schema();
    let mut group = c.benchmark_group("schema_decode");
    group.sample_size(10);

    for size in benchmark_sizes() {
        let bytes = payload(size);
        group.throughput(Throughput::Bytes(size as u64));
        group.bench_with_input(
            BenchmarkId::from_parameter(format_bytes(size)),
            &bytes,
            |b, bytes| {
                b.iter(|| {
                    let decoded = schema::decode(
                        black_box(&schema),
                        MESSAGE_NAME,
                        black_box(bytes),
                        Language::English,
                    )
                    .expect("benchmark payload should decode");
                    black_box(decoded);
                });
            },
        );
    }

    group.finish();
}

fn schema_encode(c: &mut Criterion) {
    let schema = compile_schema();
    let mut group = c.benchmark_group("schema_encode");
    group.sample_size(10);

    for size in benchmark_sizes() {
        let json = json_payload(size);
        group.throughput(Throughput::Bytes(size as u64));
        group.bench_with_input(
            BenchmarkId::from_parameter(format_bytes(size)),
            &json,
            |b, json| {
                b.iter(|| {
                    let encoded = schema::encode(
                        black_box(&schema),
                        MESSAGE_NAME,
                        black_box(json),
                        Language::English,
                    )
                    .expect("benchmark JSON should encode");
                    black_box(encoded);
                });
            },
        );
    }

    group.finish();
}

fn wire_parse(c: &mut Criterion) {
    let mut group = c.benchmark_group("wire_parse");
    group.sample_size(10);

    for size in benchmark_sizes() {
        let bytes = payload(size);
        group.throughput(Throughput::Bytes(size as u64));
        group.bench_with_input(
            BenchmarkId::from_parameter(format_bytes(size)),
            &bytes,
            |b, bytes| {
                b.iter(|| {
                    let fields = wire::parse_message(black_box(bytes), Language::English)
                        .expect("benchmark payload should parse");
                    black_box(fields);
                });
            },
        );
    }

    group.finish();
}

fn wire_render_pipeline(c: &mut Criterion) {
    let mut group = c.benchmark_group("wire_render_pipeline");
    group.sample_size(10);

    for size in benchmark_sizes() {
        let bytes = payload(size);
        group.throughput(Throughput::Bytes(size as u64));
        group.bench_with_input(
            BenchmarkId::from_parameter(format_bytes(size)),
            &bytes,
            |b, bytes| {
                b.iter(|| {
                    let fields = wire::parse_message(black_box(bytes), Language::English)
                        .expect("benchmark payload should parse");
                    let rows = wire::flatten(&fields, Language::English);
                    let dump = codec::hexdump(bytes, Language::English);
                    let base64 = codec::to_base64(bytes);
                    black_box((rows, dump, base64));
                });
            },
        );
    }

    group.finish();
}

fn format_bytes(size: usize) -> String {
    if size >= MIB {
        format!("{} MiB", size / MIB)
    } else {
        format!("{} KiB", size / KIB)
    }
}

criterion_group!(
    protobuf,
    schema_decode,
    schema_encode,
    wire_parse,
    wire_render_pipeline
);
criterion_main!(protobuf);
