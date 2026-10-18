use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
};

use packet_dissector::{
    dissector::{DispatchHint, DissectResult, Dissector, TcpStreamContext, TcpStreamKey},
    error::PacketError,
    field::FieldValue,
    registry::DissectorRegistry,
};
use pcap_parser::{
    PcapBlockOwned,
    pcap::LegacyPcapSlice,
    pcapng::{Block as PcapNgBlock, PcapNGSlice},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptureFormat {
    Classic,
    NextGeneration,
}

pub(crate) struct CapturePacket<'a> {
    pub index: usize,
    pub link_type: u32,
    pub timestamp_us: Option<i64>,
    pub file_offset: usize,
    pub captured_len: usize,
    pub original_len: usize,
    pub data: &'a [u8],
}

pub(crate) struct CaptureRead<'a> {
    pub format: CaptureFormat,
    pub packets: Vec<CapturePacket<'a>>,
    pub complete: bool,
    pub issue: Option<&'static str>,
}

pub(crate) struct Http2DataFrame {
    pub tcp_stream_id: u32,
    pub direction: String,
    pub http2_stream_id: u32,
    pub flags: u8,
    pub payload: Vec<u8>,
    pub stream_offset: usize,
    pub packet_index: usize,
    pub completion_packet_index: usize,
    pub timestamp_us: Option<i64>,
    pub completion_timestamp_us: Option<i64>,
    pub capture_file_offset: Option<usize>,
    pub capture_file_contiguous_bytes: usize,
}

pub(crate) struct GrpcMessage {
    pub tcp_stream_id: u32,
    pub direction: String,
    pub http2_stream_id: u32,
    pub tcp_stream_offset: usize,
    pub capture_file_offset: Option<usize>,
    pub packet_start: usize,
    pub packet_end: usize,
    pub timestamp_start_us: Option<i64>,
    pub timestamp_end_us: Option<i64>,
    pub declared_len: Option<u32>,
    pub compressed: bool,
    pub payload: Vec<u8>,
    pub issue: Option<&'static str>,
}

pub(crate) struct CaptureFlowIssue {
    pub tcp_stream_id: u32,
    pub direction: String,
    pub issue: &'static str,
}

pub(crate) struct CaptureAnalysis {
    pub format: CaptureFormat,
    pub packets_processed: usize,
    pub complete: bool,
    pub issue: Option<&'static str>,
    pub data_frames: Vec<Http2DataFrame>,
    pub grpc_messages: Vec<GrpcMessage>,
    pub flow_issues: Vec<CaptureFlowIssue>,
    pub tls_flows: Vec<CaptureFlowIssue>,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct FlowDirectionKey {
    tcp_stream_id: u32,
    source: String,
    source_port: u16,
    destination: String,
    destination_port: u16,
}

impl FlowDirectionKey {
    fn label(&self) -> String {
        format!(
            "{}:{} -> {}:{}",
            self.source, self.source_port, self.destination, self.destination_port
        )
    }
}

struct TcpPacketInfo<'a> {
    key: FlowDirectionKey,
    payload_sequence: u32,
    flags: u8,
    payload_offset: usize,
    payload_file_offset: usize,
    payload: &'a [u8],
}

struct SequenceSegment<'a> {
    sequence: u32,
    payload_file_offset: usize,
    payload: &'a [u8],
    packet_index: usize,
    timestamp_us: Option<i64>,
}

#[derive(Clone, Copy)]
struct CaptureLocation {
    packet_index: usize,
    timestamp_us: Option<i64>,
    file_offset: usize,
    contiguous_bytes: usize,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct GrpcAssemblyKey {
    tcp_stream_id: u32,
    direction: String,
    http2_stream_id: u32,
}

struct PayloadOrigin {
    start: usize,
    end: usize,
    stream_offset: usize,
    packet_index: usize,
    completion_packet_index: usize,
    timestamp_us: Option<i64>,
    completion_timestamp_us: Option<i64>,
    capture_file_offset: Option<usize>,
    capture_file_contiguous_bytes: usize,
}

#[derive(Default)]
struct GrpcAssembler {
    bytes: Vec<u8>,
    origins: Vec<PayloadOrigin>,
}

struct GrpcOrigin {
    stream_offset: usize,
    capture_file_offset: Option<usize>,
    packet_start: usize,
    packet_end: usize,
    timestamp_start_us: Option<i64>,
    timestamp_end_us: Option<i64>,
}

struct FlowProgress<'a> {
    key: FlowDirectionKey,
    base_sequence: Option<u32>,
    http2_offset: usize,
    segments: Vec<SequenceSegment<'a>>,
    issues: Vec<&'static str>,
    tcp_reassembly_pending: bool,
}

impl<'a> FlowProgress<'a> {
    fn new(key: FlowDirectionKey) -> Self {
        Self {
            key,
            base_sequence: None,
            http2_offset: 0,
            segments: Vec::new(),
            issues: Vec::new(),
            tcp_reassembly_pending: false,
        }
    }

    fn add_issue(&mut self, issue: &'static str) {
        if !self.issues.contains(&issue) {
            self.issues.push(issue);
        }
    }

    fn record_segment(&mut self, info: &TcpPacketInfo<'a>, packet: &CapturePacket<'_>) {
        if info.payload.is_empty() {
            return;
        }
        self.base_sequence.get_or_insert(info.payload_sequence);
        self.segments.push(SequenceSegment {
            sequence: info.payload_sequence,
            payload_file_offset: info.payload_file_offset,
            payload: info.payload,
            packet_index: packet.index,
            timestamp_us: packet.timestamp_us,
        });
    }

    fn capture_location(&self, stream_offset: usize) -> Option<CaptureLocation> {
        let base = self.base_sequence?;
        let sequence = base.wrapping_add(stream_offset as u32);
        self.segments.iter().find_map(|segment| {
            let offset = sequence.wrapping_sub(segment.sequence) as usize;
            (offset < segment.payload.len()).then_some(CaptureLocation {
                packet_index: segment.packet_index,
                timestamp_us: segment.timestamp_us,
                file_offset: segment.payload_file_offset.saturating_add(offset),
                contiguous_bytes: segment.payload.len().saturating_sub(offset),
            })
        })
    }

    fn sequence_quality(&self) -> (bool, bool) {
        let Some(base) = self.base_sequence else {
            return (false, false);
        };

        let mut exact_segments = HashMap::<(i64, usize), &'a [u8]>::new();
        let mut ranges = Vec::new();
        let mut conflict = false;
        for segment in &self.segments {
            let start = i64::from(segment.sequence.wrapping_sub(base) as i32);
            let key = (start, segment.payload.len());
            if let Some(previous) = exact_segments.get(&key) {
                if *previous != segment.payload {
                    conflict = true;
                }
                continue;
            }
            exact_segments.insert(key, segment.payload);
            ranges.push((start, start + segment.payload.len() as i64));
        }
        ranges.sort_unstable();
        let Some((_, mut end)) = ranges.first().copied() else {
            return (false, conflict);
        };
        let mut gap = false;
        for (start, next_end) in ranges.into_iter().skip(1) {
            if start > end {
                gap = true;
            } else if start < end {
                conflict = true;
            }
            end = end.max(next_end);
        }
        (gap, conflict)
    }
}

pub(crate) fn parse_capture(
    input: &[u8],
    max_bytes: usize,
    max_packets: usize,
) -> Result<CaptureRead<'_>, &'static str> {
    if input.len() > max_bytes {
        return Err("Capture exceeds the file-size limit");
    }

    match identify(input)? {
        CaptureFormat::Classic => parse_classic(input, max_packets),
        CaptureFormat::NextGeneration => parse_next_generation(input, max_packets),
    }
}

fn identify(input: &[u8]) -> Result<CaptureFormat, &'static str> {
    if input.starts_with(&[0x0a, 0x0d, 0x0d, 0x0a]) {
        Ok(CaptureFormat::NextGeneration)
    } else if is_classic_magic(input) {
        Ok(CaptureFormat::Classic)
    } else {
        Err("Unsupported or invalid capture format")
    }
}

fn parse_classic(input: &[u8], max_packets: usize) -> Result<CaptureRead<'_>, &'static str> {
    let reader = LegacyPcapSlice::from_slice(input).map_err(|_| "Invalid PCAP header")?;
    let link_type = u32::try_from(reader.header.network.0).unwrap_or(u32::MAX);
    let fractional_resolution = if is_nanosecond_pcap(input) {
        1_000_000_000
    } else {
        1_000_000
    };
    let mut capture = CaptureRead {
        format: CaptureFormat::Classic,
        packets: Vec::new(),
        complete: true,
        issue: None,
    };

    for block in reader {
        if capture.packets.len() >= max_packets {
            capture.complete = false;
            capture.issue = Some("Capture reached the packet-count limit");
            break;
        }
        match block {
            Ok(PcapBlockOwned::Legacy(packet)) => {
                let data = packet.data;
                capture.packets.push(CapturePacket {
                    index: capture.packets.len(),
                    link_type,
                    timestamp_us: timestamp_us(
                        i64::from(packet.ts_sec),
                        u64::from(packet.ts_usec),
                        fractional_resolution,
                        0,
                    ),
                    file_offset: input_offset(input, data),
                    captured_len: data.len(),
                    original_len: packet.origlen as usize,
                    data,
                });
            }
            Ok(_) => {}
            Err(_) => {
                capture.complete = false;
                capture.issue = Some("Capture contains a truncated or malformed PCAP record");
                break;
            }
        }
    }

    Ok(capture)
}

#[derive(Clone, Copy)]
struct InterfaceInfo {
    link_type: u32,
    snaplen: u32,
    timestamp_resolution: Option<u64>,
    timestamp_offset_seconds: i64,
}

fn parse_next_generation(
    input: &[u8],
    max_packets: usize,
) -> Result<CaptureRead<'_>, &'static str> {
    let reader = PcapNGSlice::from_slice(input).map_err(|_| "Invalid PCAPNG section header")?;
    let mut interfaces = Vec::<InterfaceInfo>::new();
    let mut capture = CaptureRead {
        format: CaptureFormat::NextGeneration,
        packets: Vec::new(),
        complete: true,
        issue: None,
    };

    for block in reader {
        let block = match block {
            Ok(PcapBlockOwned::NG(block)) => block,
            Ok(_) => continue,
            Err(_) => {
                capture.complete = false;
                capture.issue = Some("Capture contains a truncated or malformed PCAPNG block");
                break;
            }
        };

        match block {
            PcapNgBlock::SectionHeader(_) => interfaces.clear(),
            PcapNgBlock::InterfaceDescription(interface) => {
                interfaces.push(InterfaceInfo {
                    link_type: u32::try_from(interface.linktype.0).unwrap_or(u32::MAX),
                    snaplen: interface.snaplen,
                    timestamp_resolution: interface.ts_resolution(),
                    timestamp_offset_seconds: interface.ts_offset(),
                });
            }
            PcapNgBlock::EnhancedPacket(packet) => {
                if capture.packets.len() >= max_packets {
                    capture.complete = false;
                    capture.issue = Some("Capture reached the packet-count limit");
                    break;
                }
                let Some(interface) = interfaces.get(packet.if_id as usize).copied() else {
                    capture.complete = false;
                    capture.issue = Some("PCAPNG packet references an unknown interface");
                    break;
                };
                let Some(data) = packet.data.get(..packet.caplen as usize) else {
                    capture.complete = false;
                    capture.issue = Some("PCAPNG packet has an invalid captured length");
                    break;
                };
                let ticks = (u64::from(packet.ts_high) << 32) | u64::from(packet.ts_low);
                capture.packets.push(CapturePacket {
                    index: capture.packets.len(),
                    link_type: interface.link_type,
                    timestamp_us: interface.timestamp_resolution.and_then(|resolution| {
                        timestamp_us(0, ticks, resolution, interface.timestamp_offset_seconds)
                    }),
                    file_offset: input_offset(input, data),
                    captured_len: data.len(),
                    original_len: packet.origlen as usize,
                    data,
                });
            }
            PcapNgBlock::SimplePacket(packet) => {
                if capture.packets.len() >= max_packets {
                    capture.complete = false;
                    capture.issue = Some("Capture reached the packet-count limit");
                    break;
                }
                let Some(interface) = interfaces.first().copied() else {
                    capture.complete = false;
                    capture.issue = Some("PCAPNG packet has no interface description");
                    break;
                };
                let captured_len = if interface.snaplen == 0 {
                    packet.origlen as usize
                } else {
                    (packet.origlen as usize).min(interface.snaplen as usize)
                };
                let Some(data) = packet.data.get(..captured_len) else {
                    capture.complete = false;
                    capture.issue = Some("PCAPNG packet has an invalid captured length");
                    break;
                };
                capture.packets.push(CapturePacket {
                    index: capture.packets.len(),
                    link_type: interface.link_type,
                    timestamp_us: None,
                    file_offset: input_offset(input, data),
                    captured_len: data.len(),
                    original_len: packet.origlen as usize,
                    data,
                });
            }
            _ => {}
        }
    }

    Ok(capture)
}

fn timestamp_us(seconds: i64, fraction: u64, resolution: u64, offset_seconds: i64) -> Option<i64> {
    if resolution == 0 {
        return None;
    }
    let total_seconds = i128::from(seconds).checked_add(i128::from(offset_seconds))?;
    let fractional_microseconds =
        u128::from(fraction).checked_mul(1_000_000)? / u128::from(resolution);
    let timestamp = total_seconds
        .checked_mul(1_000_000)?
        .checked_add(i128::try_from(fractional_microseconds).ok()?)?;
    i64::try_from(timestamp).ok()
}

fn input_offset(input: &[u8], data: &[u8]) -> usize {
    (data.as_ptr() as usize).saturating_sub(input.as_ptr() as usize)
}

fn is_classic_magic(input: &[u8]) -> bool {
    matches!(
        input.get(..4),
        Some([0xa1, 0xb2, 0xc3, 0xd4])
            | Some([0xd4, 0xc3, 0xb2, 0xa1])
            | Some([0xa1, 0xb2, 0x3c, 0x4d])
            | Some([0x4d, 0x3c, 0xb2, 0xa1])
    )
}

fn is_nanosecond_pcap(input: &[u8]) -> bool {
    matches!(
        input.get(..4),
        Some([0xa1, 0xb2, 0x3c, 0x4d]) | Some([0x4d, 0x3c, 0xb2, 0xa1])
    )
}

const HTTP2_CONNECTION_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

pub(crate) fn registry_for_ports(ports: &[u16]) -> Result<DissectorRegistry, &'static str> {
    let mut registry = DissectorRegistry::default();
    let factory_registry = DissectorRegistry::default();
    let http2 = || {
        factory_registry
            .create_dissector_by_name("http2")
            .map(|decoder| {
                Box::new(PrefaceGatedHttp2 {
                    decoder,
                    tracked: Mutex::new(HashSet::new()),
                }) as Box<dyn Dissector>
            })
            .ok_or("HTTP/2 dissector is unavailable")
    };

    if ports.contains(&80) {
        registry.register_by_tcp_port_or_replace(80, http2()?);
    } else {
        registry.register_by_tcp_port_or_replace(80, Box::new(IgnoreTcpPayload));
    }

    let mut registered = HashSet::new();
    for &port in ports.iter().filter(|port| **port != 80) {
        if registered.insert(port) {
            registry
                .register_by_tcp_port(port, http2()?)
                .map_err(|_| "Unable to register the selected HTTP/2 port")?;
        }
    }

    Ok(registry)
}

struct IgnoreTcpPayload;

impl Dissector for IgnoreTcpPayload {
    fn name(&self) -> &'static str {
        "Unselected TCP payload"
    }

    fn short_name(&self) -> &'static str {
        "UNSELECTED"
    }

    fn field_descriptors(&self) -> &'static [packet_dissector::field::FieldDescriptor] {
        &[]
    }

    fn dissect<'pkt>(
        &self,
        data: &'pkt [u8],
        _buf: &mut packet_dissector::packet::DissectBuffer<'pkt>,
        _offset: usize,
    ) -> Result<DissectResult, PacketError> {
        Ok(DissectResult::new(data.len(), DispatchHint::End))
    }
}

struct PrefaceGatedHttp2 {
    decoder: Box<dyn Dissector>,
    tracked: Mutex<HashSet<TcpStreamKey>>,
}

impl Dissector for PrefaceGatedHttp2 {
    fn name(&self) -> &'static str {
        self.decoder.name()
    }

    fn short_name(&self) -> &'static str {
        self.decoder.short_name()
    }

    fn field_descriptors(&self) -> &'static [packet_dissector::field::FieldDescriptor] {
        self.decoder.field_descriptors()
    }

    fn dissect<'pkt>(
        &self,
        data: &'pkt [u8],
        buf: &mut packet_dissector::packet::DissectBuffer<'pkt>,
        offset: usize,
    ) -> Result<DissectResult, PacketError> {
        self.decoder.dissect(data, buf, offset)
    }

    fn dissect_tcp_stream<'pkt>(
        &self,
        data: &'pkt [u8],
        buf: &mut packet_dissector::packet::DissectBuffer<'pkt>,
        offset: usize,
        stream: &TcpStreamContext,
    ) -> Result<DissectResult, PacketError> {
        let key = stream.stream_key;
        if self
            .tracked
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .contains(&key)
        {
            return self.decoder.dissect_tcp_stream(data, buf, offset, stream);
        }
        if data.starts_with(HTTP2_CONNECTION_PREFACE) {
            let reverse = stream.reverse_key();
            let mut tracked = self
                .tracked
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            tracked.insert(key);
            tracked.insert(reverse);
            drop(tracked);
            return self.decoder.dissect_tcp_stream(data, buf, offset, stream);
        }
        if HTTP2_CONNECTION_PREFACE.starts_with(data) {
            return Err(PacketError::Truncated {
                expected: HTTP2_CONNECTION_PREFACE.len(),
                actual: data.len(),
            });
        }
        Ok(DissectResult::new(data.len(), DispatchHint::End))
    }

    fn release_tcp_stream(&self, stream_key: &TcpStreamKey) {
        self.tracked
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(stream_key);
        self.decoder.release_tcp_stream(stream_key);
    }

    fn visit_sub_dissectors(&self, visit: &mut dyn FnMut(&dyn Dissector)) {
        self.decoder.visit_sub_dissectors(visit);
    }
}

pub(crate) fn collect_http2_data_frames(
    input: &[u8],
    max_bytes: usize,
    max_packets: usize,
    ports: &[u16],
) -> Result<CaptureAnalysis, &'static str> {
    const MAX_DATA_FRAMES: usize = 4096;
    const MAX_EXTRACTED_DATA_BYTES: usize = 8 * 1024 * 1024;

    let capture = parse_capture(input, max_bytes, max_packets)?;
    let registry = registry_for_ports(ports)?;
    let mut analysis = CaptureAnalysis {
        format: capture.format,
        packets_processed: 0,
        complete: capture.complete,
        issue: capture.issue,
        data_frames: Vec::new(),
        grpc_messages: Vec::new(),
        flow_issues: Vec::new(),
        tls_flows: Vec::new(),
    };
    let mut flows = HashMap::<FlowDirectionKey, FlowProgress<'_>>::new();
    let mut grpc_streams = HashSet::<(u32, u32)>::new();
    let mut tls_seen = HashSet::<FlowDirectionKey>::new();
    let mut extracted_data_bytes = 0usize;

    'packets: for packet in &capture.packets {
        analysis.packets_processed += 1;
        let mut buffer = packet_dissector::packet::DissectBuffer::new();
        let dissection =
            registry.dissect_with_link_type(packet.data, packet.link_type, &mut buffer);
        let Some(tcp_layer) = buffer.layer_by_name("TCP") else {
            if dissection.is_err() {
                analysis.complete = false;
                analysis
                    .issue
                    .get_or_insert("Some captured packets could not be dissected");
            }
            if packet.captured_len < packet.original_len {
                analysis.complete = false;
                analysis
                    .issue
                    .get_or_insert("One or more capture packets were snaplen-truncated");
            }
            continue;
        };
        let Some(info) = tcp_packet_info(&buffer, tcp_layer, packet) else {
            continue;
        };
        let flow = flows
            .entry(info.key.clone())
            .or_insert_with(|| FlowProgress::new(info.key.clone()));
        flow.record_segment(&info, packet);

        if packet.captured_len < packet.original_len {
            flow.add_issue("TCP packet was snaplen-truncated");
            analysis.complete = false;
            analysis
                .issue
                .get_or_insert("One or more capture packets were snaplen-truncated");
        }
        if buffer.field_u8(tcp_layer, "reassembly_in_progress") == Some(1) {
            flow.tcp_reassembly_pending = true;
        } else if !info.payload.is_empty() {
            flow.tcp_reassembly_pending = false;
        }
        if buffer
            .field_u32(tcp_layer, "reassembly_evicted")
            .unwrap_or(0)
            > 0
        {
            flow.add_issue("TCP reassembly evicted buffered streams at its memory limit");
            analysis.complete = false;
            analysis
                .issue
                .get_or_insert("TCP reassembly reached its memory limit");
        }
        if dissection.is_err() {
            flow.add_issue("A packet in this TCP flow could not be fully dissected");
            analysis.complete = false;
            analysis
                .issue
                .get_or_insert("Some captured packets could not be dissected");
        }
        if is_tls_record(info.payload) && tls_seen.insert(info.key.clone()) {
            analysis.tls_flows.push(CaptureFlowIssue {
                tcp_stream_id: info.key.tcp_stream_id,
                direction: info.key.label(),
                issue: "TLS-encrypted traffic was detected and was not decrypted",
            });
        }

        let batch_base = flow.http2_offset;
        let mut batch_cursor = 0usize;
        for layer in buffer.layers().iter().filter(|layer| layer.name == "HTTP2") {
            let Some(frame_type) = buffer.field_u8(layer, "frame_type") else {
                continue;
            };
            let Some(frame_length) = buffer.field_u32(layer, "frame_length") else {
                continue;
            };
            let preface_length = if buffer.field_u8(layer, "magic") == Some(1) {
                HTTP2_CONNECTION_PREFACE.len()
            } else {
                0
            };
            let consumed = preface_length
                .saturating_add(9)
                .saturating_add(frame_length as usize);
            if layer.range.end.saturating_sub(layer.range.start) < consumed {
                continue;
            }
            let layer_payload = buffer.field_by_name(layer, "payload");
            let packet_backed = layer_payload.is_some_and(|field| match &field.value {
                FieldValue::Bytes(bytes) => slice_within(packet.data, bytes),
                _ => false,
            });
            let logical_layer_start = batch_base.saturating_add(batch_cursor);
            batch_cursor = batch_cursor.saturating_add(consumed);

            let Some(http2_stream_id) = buffer.field_u32(layer, "stream_id") else {
                continue;
            };
            if frame_type == 0x01 && has_grpc_content_type(&buffer, layer) {
                grpc_streams.insert((info.key.tcp_stream_id, http2_stream_id));
                continue;
            }
            if frame_type != 0x00
                || !grpc_streams.contains(&(info.key.tcp_stream_id, http2_stream_id))
            {
                continue;
            }
            let Some(payload_field) = buffer.field_by_name(layer, "payload") else {
                continue;
            };
            let FieldValue::Bytes(raw_payload) = &payload_field.value else {
                continue;
            };
            let flags = buffer.field_u8(layer, "flags").unwrap_or(0);
            let mut grpc_payload = *raw_payload;
            let mut padding_bytes = 0usize;
            if flags & 0x08 != 0 {
                let Some(&padding_len) = grpc_payload.first() else {
                    flow.add_issue("Malformed padded HTTP/2 DATA frame");
                    analysis.complete = false;
                    continue;
                };
                let padding_len = usize::from(padding_len);
                if padding_len + 1 > grpc_payload.len() {
                    flow.add_issue("Malformed padded HTTP/2 DATA frame");
                    analysis.complete = false;
                    continue;
                }
                grpc_payload = &grpc_payload[1..grpc_payload.len() - padding_len];
                padding_bytes = 1;
            }
            if grpc_payload.is_empty() {
                continue;
            }
            if analysis.data_frames.len() >= MAX_DATA_FRAMES
                || extracted_data_bytes.saturating_add(grpc_payload.len())
                    > MAX_EXTRACTED_DATA_BYTES
            {
                flow.add_issue("HTTP/2 DATA extraction reached its output limit");
                analysis.complete = false;
                analysis
                    .issue
                    .get_or_insert("HTTP/2 DATA extraction reached its output limit");
                break 'packets;
            }
            let payload_relative_start =
                payload_field.range.start.saturating_sub(layer.range.start);
            let stream_offset = if packet_backed {
                let base_sequence = flow.base_sequence.unwrap_or(info.payload_sequence);
                (info.payload_sequence.wrapping_sub(base_sequence) as usize)
                    .saturating_add(
                        payload_field
                            .range
                            .start
                            .saturating_sub(info.payload_offset),
                    )
                    .saturating_add(padding_bytes)
            } else {
                logical_layer_start
                    .saturating_add(payload_relative_start)
                    .saturating_add(padding_bytes)
            };
            let direct_location = packet_backed.then_some(CaptureLocation {
                packet_index: packet.index,
                timestamp_us: packet.timestamp_us,
                file_offset: packet
                    .file_offset
                    .saturating_add(payload_field.range.start)
                    .saturating_add(padding_bytes),
                contiguous_bytes: grpc_payload.len(),
            });
            let location = flow.capture_location(stream_offset).or(direct_location);
            let capture_file_contiguous_bytes = location.map_or(0, |location| {
                location.contiguous_bytes.min(grpc_payload.len())
            });
            analysis.data_frames.push(Http2DataFrame {
                tcp_stream_id: info.key.tcp_stream_id,
                direction: info.key.label(),
                http2_stream_id,
                flags,
                payload: grpc_payload.to_vec(),
                stream_offset,
                packet_index: location.map_or(packet.index, |location| location.packet_index),
                completion_packet_index: packet.index,
                timestamp_us: location.and_then(|location| location.timestamp_us),
                completion_timestamp_us: packet.timestamp_us,
                capture_file_offset: location.map(|location| location.file_offset),
                capture_file_contiguous_bytes,
            });
            extracted_data_bytes += grpc_payload.len();
        }
        flow.http2_offset = batch_base.saturating_add(batch_cursor);
    }

    for flow in flows.values_mut() {
        if flow.tcp_reassembly_pending {
            flow.add_issue("TCP bytes remain buffered for reassembly");
            analysis.complete = false;
        }
        let (gap, overlap) = flow.sequence_quality();
        if gap {
            flow.add_issue("TCP sequence gaps were detected in this direction");
            analysis.complete = false;
        }
        if overlap {
            flow.add_issue("Overlapping TCP segments may contain conflicting retransmission bytes");
            analysis.complete = false;
        }
        analysis
            .flow_issues
            .extend(flow.issues.iter().map(|issue| CaptureFlowIssue {
                tcp_stream_id: flow.key.tcp_stream_id,
                direction: flow.key.label(),
                issue,
            }));
    }

    let (messages, complete, issue) = assemble_grpc_frames(&analysis.data_frames);
    analysis.grpc_messages = messages;
    if !complete {
        analysis.complete = false;
        analysis
            .issue
            .get_or_insert(issue.unwrap_or("Some gRPC messages were incomplete or unsupported"));
    }

    Ok(analysis)
}

fn assemble_grpc_frames(
    frames: &[Http2DataFrame],
) -> (Vec<GrpcMessage>, bool, Option<&'static str>) {
    const MAX_STREAMS: usize = 512;
    const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
    const MAX_BUFFERED_BYTES: usize = 4 * 1024 * 1024;
    const MAX_MESSAGES: usize = 128;

    let mut assemblers = HashMap::<GrpcAssemblyKey, GrpcAssembler>::new();
    let mut buffered_bytes = 0usize;
    let mut messages = Vec::new();
    let mut complete = true;
    let mut issue = None;

    'frames: for frame in frames {
        if messages.len() >= MAX_MESSAGES {
            complete = false;
            issue.get_or_insert("gRPC message count reached its resource limit");
            break 'frames;
        }
        if frame.payload.is_empty() {
            continue;
        }
        let key = GrpcAssemblyKey {
            tcp_stream_id: frame.tcp_stream_id,
            direction: frame.direction.clone(),
            http2_stream_id: frame.http2_stream_id,
        };
        if !assemblers.contains_key(&key) && assemblers.len() >= MAX_STREAMS {
            complete = false;
            issue.get_or_insert("gRPC stream state reached its resource limit");
            continue;
        }
        if buffered_bytes.saturating_add(frame.payload.len()) > MAX_BUFFERED_BYTES {
            complete = false;
            issue.get_or_insert("Buffered gRPC data reached its resource limit");
            continue;
        }

        let assembler = assemblers.entry(key.clone()).or_default();
        let start = assembler.bytes.len();
        assembler.bytes.extend_from_slice(&frame.payload);
        assembler.origins.push(PayloadOrigin {
            start,
            end: start + frame.payload.len(),
            stream_offset: frame.stream_offset,
            packet_index: frame.packet_index,
            completion_packet_index: frame.completion_packet_index,
            timestamp_us: frame.timestamp_us,
            completion_timestamp_us: frame.completion_timestamp_us,
            capture_file_offset: frame.capture_file_offset,
            capture_file_contiguous_bytes: frame.capture_file_contiguous_bytes,
        });
        buffered_bytes += frame.payload.len();

        loop {
            if assembler.bytes.len() < 5 {
                break;
            }
            let compressed_flag = assembler.bytes[0];
            let declared_len = u32::from_be_bytes([
                assembler.bytes[1],
                assembler.bytes[2],
                assembler.bytes[3],
                assembler.bytes[4],
            ]);
            let total_len = 5usize.saturating_add(declared_len as usize);
            if declared_len as usize > MAX_MESSAGE_BYTES {
                let origin = assembler.origin_for(5);
                messages.push(grpc_message(
                    &key,
                    origin,
                    Some(declared_len),
                    compressed_flag == 1,
                    Vec::new(),
                    Some("gRPC message exceeded its size limit"),
                ));
                buffered_bytes = buffered_bytes.saturating_sub(assembler.bytes.len());
                assembler.bytes.clear();
                assembler.origins.clear();
                complete = false;
                issue.get_or_insert("A gRPC message exceeded its size limit");
                break;
            }
            if assembler.bytes.len() < total_len {
                break;
            }
            let origin = assembler.origin_for(total_len);
            let (compressed, payload, message_issue) = match compressed_flag {
                0 => (false, assembler.bytes[5..total_len].to_vec(), None),
                1 => (
                    true,
                    Vec::new(),
                    Some("Compressed gRPC messages are not decoded locally"),
                ),
                _ => (false, Vec::new(), Some("Invalid gRPC compression flag")),
            };
            messages.push(grpc_message(
                &key,
                origin,
                Some(declared_len),
                compressed,
                payload,
                message_issue,
            ));
            buffered_bytes = buffered_bytes.saturating_sub(total_len);
            assembler.consume(total_len);
            if message_issue.is_some() {
                complete = false;
                issue.get_or_insert(message_issue.unwrap());
            }
            if messages.len() >= MAX_MESSAGES {
                complete = false;
                issue.get_or_insert("gRPC message count reached its resource limit");
                break;
            }
        }
    }

    for (key, assembler) in assemblers {
        if assembler.bytes.is_empty() {
            continue;
        }
        if messages.len() >= MAX_MESSAGES {
            complete = false;
            issue.get_or_insert("gRPC message count reached its resource limit");
            break;
        }
        let origin = assembler.origin_for(assembler.bytes.len());
        let declared_len = (assembler.bytes.len() >= 5).then(|| {
            u32::from_be_bytes([
                assembler.bytes[1],
                assembler.bytes[2],
                assembler.bytes[3],
                assembler.bytes[4],
            ])
        });
        messages.push(grpc_message(
            &key,
            origin,
            declared_len,
            assembler.bytes.first() == Some(&1),
            Vec::new(),
            Some("Incomplete gRPC message at the end of the capture"),
        ));
        complete = false;
        issue.get_or_insert("One or more gRPC messages were incomplete at capture end");
    }

    (messages, complete, issue)
}

fn grpc_message(
    key: &GrpcAssemblyKey,
    origin: GrpcOrigin,
    declared_len: Option<u32>,
    compressed: bool,
    payload: Vec<u8>,
    issue: Option<&'static str>,
) -> GrpcMessage {
    GrpcMessage {
        tcp_stream_id: key.tcp_stream_id,
        direction: key.direction.clone(),
        http2_stream_id: key.http2_stream_id,
        tcp_stream_offset: origin.stream_offset,
        capture_file_offset: origin.capture_file_offset,
        packet_start: origin.packet_start,
        packet_end: origin.packet_end,
        timestamp_start_us: origin.timestamp_start_us,
        timestamp_end_us: origin.timestamp_end_us,
        declared_len,
        compressed,
        payload,
        issue,
    }
}

impl GrpcAssembler {
    fn origin_for(&self, byte_count: usize) -> GrpcOrigin {
        let mut first = None;
        let mut last = None;
        for origin in &self.origins {
            if origin.start >= byte_count || origin.end == 0 {
                break;
            }
            if origin.start < byte_count && origin.end > 0 {
                first.get_or_insert(origin);
                last = Some(origin);
            }
        }
        let first = first.or_else(|| self.origins.first());
        let last = last.or(first);
        let Some(first) = first else {
            return GrpcOrigin {
                stream_offset: 0,
                capture_file_offset: None,
                packet_start: 0,
                packet_end: 0,
                timestamp_start_us: None,
                timestamp_end_us: None,
            };
        };
        GrpcOrigin {
            stream_offset: first.stream_offset,
            capture_file_offset: (first.start == 0
                || first.capture_file_contiguous_bytes > first.start)
                .then_some(first.capture_file_offset)
                .flatten()
                .map(|offset| offset.saturating_add(first.start)),
            packet_start: first.packet_index,
            packet_end: last.map_or(first.completion_packet_index, |origin| {
                origin.completion_packet_index
            }),
            timestamp_start_us: first.timestamp_us,
            timestamp_end_us: last.and_then(|origin| origin.completion_timestamp_us),
        }
    }

    fn consume(&mut self, byte_count: usize) {
        self.bytes.drain(..byte_count);
        self.origins.retain_mut(|origin| {
            if origin.end <= byte_count {
                return false;
            }
            let consumed = byte_count.saturating_sub(origin.start);
            origin.start = origin.start.saturating_sub(byte_count);
            origin.end -= byte_count;
            origin.stream_offset = origin.stream_offset.saturating_add(consumed);
            if consumed > 0 {
                if consumed < origin.capture_file_contiguous_bytes {
                    origin.capture_file_offset = origin
                        .capture_file_offset
                        .map(|offset| offset.saturating_add(consumed));
                    origin.capture_file_contiguous_bytes -= consumed;
                } else {
                    origin.capture_file_offset = None;
                    origin.capture_file_contiguous_bytes = 0;
                }
            }
            true
        });
    }
}

fn tcp_packet_info<'a>(
    buffer: &packet_dissector::packet::DissectBuffer<'a>,
    tcp_layer: &packet_dissector::packet::Layer,
    packet: &CapturePacket<'a>,
) -> Option<TcpPacketInfo<'a>> {
    let ip_layer = buffer.layers().iter().rev().find(|layer| {
        (layer.name == "IPv4" || layer.name == "IPv6") && layer.range.start < tcp_layer.range.start
    })?;
    let source = field_address(buffer, ip_layer, "src")?;
    let destination = field_address(buffer, ip_layer, "dst")?;
    let source_port = buffer.field_u16(tcp_layer, "src_port")?;
    let destination_port = buffer.field_u16(tcp_layer, "dst_port")?;
    let tcp_stream_id = buffer.field_u32(tcp_layer, "stream_id")?;
    let sequence = buffer.field_u32(tcp_layer, "seq")?;
    let flags = buffer.field_u8(tcp_layer, "flags")?;
    let payload_offset = tcp_layer.range.end.min(packet.data.len());
    let packet_end = if ip_layer.name == "IPv4" {
        buffer
            .field_u16(ip_layer, "total_length")
            .map(|length| ip_layer.range.start.saturating_add(usize::from(length)))
    } else {
        buffer.field_u16(ip_layer, "payload_length").map(|length| {
            ip_layer
                .range
                .start
                .saturating_add(40 + usize::from(length))
        })
    }
    .unwrap_or(packet.data.len())
    .min(packet.data.len())
    .max(payload_offset);
    let payload = &packet.data[payload_offset..packet_end];
    let payload_sequence = sequence.wrapping_add(u32::from(flags & 0x02 != 0));

    Some(TcpPacketInfo {
        key: FlowDirectionKey {
            tcp_stream_id,
            source,
            source_port,
            destination,
            destination_port,
        },
        payload_sequence,
        flags,
        payload_offset,
        payload_file_offset: packet.file_offset.saturating_add(payload_offset),
        payload,
    })
}

fn field_address(
    buffer: &packet_dissector::packet::DissectBuffer<'_>,
    layer: &packet_dissector::packet::Layer,
    name: &str,
) -> Option<String> {
    match &buffer.field_by_name(layer, name)?.value {
        FieldValue::Ipv4Addr(address) => Some(std::net::Ipv4Addr::from(*address).to_string()),
        FieldValue::Ipv6Addr(address) => Some(std::net::Ipv6Addr::from(*address).to_string()),
        _ => None,
    }
}

fn slice_within(container: &[u8], slice: &[u8]) -> bool {
    let container_start = container.as_ptr() as usize;
    let container_end = container_start.saturating_add(container.len());
    let slice_start = slice.as_ptr() as usize;
    let slice_end = slice_start.saturating_add(slice.len());
    slice_start >= container_start && slice_end <= container_end
}

fn has_grpc_content_type(
    buffer: &packet_dissector::packet::DissectBuffer<'_>,
    layer: &packet_dissector::packet::Layer,
) -> bool {
    let Some(headers) = buffer.field_by_name(layer, "headers") else {
        return false;
    };
    let FieldValue::Array(range) = &headers.value else {
        return false;
    };
    buffer.nested_fields(range).iter().any(|header| {
        let FieldValue::Object(range) = &header.value else {
            return false;
        };
        let fields = buffer.nested_fields(range);
        let name = fields
            .iter()
            .find(|field| field.name() == "name")
            .and_then(|field| field_text(buffer, field));
        let value = fields
            .iter()
            .find(|field| field.name() == "value")
            .and_then(|field| field_text(buffer, field));
        name.is_some_and(|name| name.eq_ignore_ascii_case("content-type"))
            && value.is_some_and(|value| value.to_ascii_lowercase().starts_with("application/grpc"))
    })
}

fn field_text(
    buffer: &packet_dissector::packet::DissectBuffer<'_>,
    field: &packet_dissector::field::Field<'_>,
) -> Option<String> {
    match &field.value {
        FieldValue::Str(value) => Some((*value).to_owned()),
        FieldValue::Bytes(value) => core::str::from_utf8(value).ok().map(str::to_owned),
        FieldValue::Scratch(range) => core::str::from_utf8(
            buffer
                .scratch()
                .get(range.start as usize..range.end as usize)?,
        )
        .ok()
        .map(str::to_owned),
        _ => None,
    }
}

fn is_tls_record(data: &[u8]) -> bool {
    matches!(data.first(), Some(0x14..=0x17))
        && data.get(1) == Some(&0x03)
        && data.get(2).is_some_and(|version| *version <= 0x04)
        && data.len() >= 5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_classic_packet_metadata_and_rejects_truncated_records() {
        let mut capture = vec![
            0xd4, 0xc3, 0xb2, 0xa1, 0x02, 0x00, 0x04, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0x00, 0x04,
            0x00, 0x00, 0x01, 0, 0, 0,
        ];
        capture.extend_from_slice(&[1, 0, 0, 0, 0x20, 0xa1, 0x07, 0x00, 3, 0, 0, 0, 3, 0, 0, 0]);
        capture.extend_from_slice(&[0xaa, 0xbb, 0xcc]);

        let parsed = parse_capture(&capture, 1024, 10).unwrap();
        assert_eq!(parsed.format, CaptureFormat::Classic);
        assert!(parsed.complete);
        assert_eq!(parsed.packets.len(), 1);
        assert_eq!(parsed.packets[0].link_type, 1);
        assert_eq!(parsed.packets[0].timestamp_us, Some(1_500_000));
        assert_eq!(parsed.packets[0].file_offset, 40);
        assert_eq!(parsed.packets[0].captured_len, 3);
        assert_eq!(parsed.packets[0].original_len, 3);
        assert_eq!(parsed.packets[0].data, [0xaa, 0xbb, 0xcc]);
        assert_eq!(
            parse_capture(&capture[..capture.len() - 1], 1024, 10)
                .unwrap()
                .issue,
            Some("Capture contains a truncated or malformed PCAP record")
        );
        assert!(matches!(
            parse_capture(&capture, 10, 10),
            Err("Capture exceeds the file-size limit")
        ));
    }

    #[test]
    fn parses_packets_across_multiple_pcapng_sections() {
        let mut capture = Vec::new();
        append_pcapng_section(&mut capture, 1, 1_500_000, &[0xaa, 0xbb, 0xcc], 4);
        append_pcapng_section(&mut capture, 113, 2_000_000, &[0xdd, 0xee, 0xff], 3);

        let parsed = parse_capture(&capture, 4096, 10).unwrap();
        assert_eq!(parsed.format, CaptureFormat::NextGeneration);
        assert!(parsed.complete);
        assert_eq!(parsed.packets.len(), 2);
        assert_eq!(parsed.packets[0].link_type, 1);
        assert_eq!(parsed.packets[0].timestamp_us, Some(1_500_000));
        assert_eq!(parsed.packets[0].file_offset, 88);
        assert_eq!(parsed.packets[0].captured_len, 3);
        assert_eq!(parsed.packets[0].original_len, 4);
        assert_eq!(parsed.packets[1].link_type, 113);
        assert_eq!(parsed.packets[1].timestamp_us, Some(2_000_000));
        assert_eq!(parsed.packets[1].file_offset, 184);

        capture.extend_from_slice(&[1, 2, 3, 4]);
        let partial = parse_capture(&capture, 4096, 10).unwrap();
        assert!(!partial.complete);
        assert_eq!(partial.packets.len(), 2);
        assert_eq!(
            partial.issue,
            Some("Capture contains a truncated or malformed PCAPNG block")
        );
    }

    fn append_pcapng_section(
        capture: &mut Vec<u8>,
        link_type: u16,
        timestamp_ticks: u64,
        packet_data: &[u8],
        original_len: u32,
    ) {
        append_le_u32(capture, 0x0a0d_0d0a);
        append_le_u32(capture, 28);
        append_le_u32(capture, 0x1a2b_3c4d);
        capture.extend_from_slice(&1u16.to_le_bytes());
        capture.extend_from_slice(&0u16.to_le_bytes());
        capture.extend_from_slice(&u64::MAX.to_le_bytes());
        append_le_u32(capture, 28);

        append_le_u32(capture, 1);
        append_le_u32(capture, 32);
        capture.extend_from_slice(&link_type.to_le_bytes());
        capture.extend_from_slice(&0u16.to_le_bytes());
        append_le_u32(capture, 65_535);
        capture.extend_from_slice(&9u16.to_le_bytes());
        capture.extend_from_slice(&1u16.to_le_bytes());
        capture.extend_from_slice(&[6, 0, 0, 0]);
        capture.extend_from_slice(&[0, 0, 0, 0]);
        append_le_u32(capture, 32);

        let padded_len = (packet_data.len() + 3) & !3;
        let block_len = 32 + padded_len;
        append_le_u32(capture, 6);
        append_le_u32(capture, block_len as u32);
        append_le_u32(capture, 0);
        append_le_u32(capture, (timestamp_ticks >> 32) as u32);
        append_le_u32(capture, timestamp_ticks as u32);
        append_le_u32(capture, packet_data.len() as u32);
        append_le_u32(capture, original_len);
        capture.extend_from_slice(packet_data);
        capture.resize(capture.len() + padded_len - packet_data.len(), 0);
        append_le_u32(capture, block_len as u32);
    }

    fn append_le_u32(bytes: &mut Vec<u8>, value: u32) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn reassembles_a_split_http2_data_frame_from_tcp() {
        use packet_dissector::{field::FieldValue, packet::DissectBuffer};

        let registry = registry_for_ports(&[50051]).unwrap();
        let mut syn_buffer = DissectBuffer::new();
        registry
            .dissect_with_link_type(&tcp_packet(1000, 50051, 0x02, &[]), 1, &mut syn_buffer)
            .unwrap();

        let mut first_payload = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n".to_vec();
        first_payload.extend_from_slice(&[0, 0, 0, 4, 0, 0, 0, 0, 0]);
        let mut preface_buffer = DissectBuffer::new();
        registry
            .dissect_with_link_type(
                &tcp_packet(1001, 50051, 0x18, &first_payload),
                1,
                &mut preface_buffer,
            )
            .unwrap();

        let grpc_frame = [0, 0, 0, 0, 7, 0x0a, 5, b'h', b'e', b'l', b'l', b'o'];
        let mut data_frame = vec![0, 0, grpc_frame.len() as u8, 0, 1];
        data_frame.extend_from_slice(&1u32.to_be_bytes());
        data_frame.extend_from_slice(&grpc_frame);
        let split = 8;
        let sequence = 1001 + first_payload.len() as u32;
        let mut first_half_buffer = DissectBuffer::new();
        registry
            .dissect_with_link_type(
                &tcp_packet(sequence, 50051, 0x18, &data_frame[..split]),
                1,
                &mut first_half_buffer,
            )
            .unwrap();

        let completed_packet =
            tcp_packet(sequence + split as u32, 50051, 0x18, &data_frame[split..]);
        let mut completed_buffer = DissectBuffer::new();
        registry
            .dissect_with_link_type(&completed_packet, 1, &mut completed_buffer)
            .unwrap();

        let layer = completed_buffer.layer_by_name("HTTP2").unwrap();
        assert_eq!(
            completed_buffer
                .field_by_name(layer, "frame_type")
                .unwrap()
                .value,
            FieldValue::U8(0)
        );
        assert_eq!(
            completed_buffer
                .field_by_name(layer, "stream_id")
                .unwrap()
                .value,
            FieldValue::U32(1)
        );
        assert_eq!(
            completed_buffer
                .field_by_name(layer, "payload")
                .unwrap()
                .value,
            FieldValue::Bytes(&grpc_frame)
        );
        assert!(completed_buffer.used_cross_packet_state());
    }

    #[test]
    fn ignores_h2c_on_unselected_port_80() {
        let registry = registry_for_ports(&[50051]).unwrap();
        let mut payload = HTTP2_CONNECTION_PREFACE.to_vec();
        payload.extend_from_slice(&http2_frame(0x04, 0, 0, &[]));
        let packet = tcp_packet(1001, 80, 0x18, &payload);
        let mut buffer = packet_dissector::packet::DissectBuffer::new();

        registry
            .dissect_with_link_type(&packet, 1, &mut buffer)
            .unwrap();
        assert!(buffer.layer_by_name("HTTP2").is_none());
    }

    #[test]
    fn extracts_grpc_data_frames_from_a_classic_pcap() {
        use base64::Engine as _;

        let mut capture = vec![
            0xd4, 0xc3, 0xb2, 0xa1, 0x02, 0x00, 0x04, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0x00, 0x04,
            0x00, 0x00, 0x01, 0, 0, 0,
        ];
        let mut sequence = 1000u32;
        append_classic_packet(&mut capture, 0, &tcp_packet(sequence, 50051, 0x02, &[]));
        sequence += 1;

        let mut first_payload = HTTP2_CONNECTION_PREFACE.to_vec();
        first_payload.extend_from_slice(&http2_frame(0x04, 0, 0, &[]));
        let headers = grpc_headers();
        first_payload.extend_from_slice(&http2_frame(0x01, 0x04, 1, &headers));
        first_payload.extend_from_slice(&http2_frame(0x01, 0x04, 3, &headers));
        append_classic_packet(
            &mut capture,
            1,
            &tcp_packet(sequence, 50051, 0x18, &first_payload),
        );
        sequence += first_payload.len() as u32;

        let grpc_frame = [0, 0, 0, 0, 7, 0x0a, 5, b'h', b'e', b'l', b'l', b'o'];
        let mut padded_prefix = vec![2];
        padded_prefix.extend_from_slice(&grpc_frame[..5]);
        padded_prefix.extend_from_slice(&[0, 0]);
        let first_data = http2_frame(0x00, 0x08, 1, &padded_prefix);
        let first_data_split = 12;
        append_classic_packet(
            &mut capture,
            2,
            &tcp_packet(sequence, 50051, 0x18, &first_data[..first_data_split]),
        );
        sequence += first_data_split as u32;
        append_classic_packet(
            &mut capture,
            3,
            &tcp_packet(sequence, 50051, 0x18, &first_data[first_data_split..]),
        );
        sequence += (first_data.len() - first_data_split) as u32;

        let other_grpc_frame = [0, 0, 0, 0, 2, 0x10, 7];
        let interleaved_data = http2_frame(0x00, 0x01, 3, &other_grpc_frame);
        append_classic_packet(
            &mut capture,
            4,
            &tcp_packet(sequence, 50051, 0x18, &interleaved_data),
        );
        sequence += interleaved_data.len() as u32;

        let second_data = http2_frame(0x00, 0x01, 1, &grpc_frame[5..]);
        append_classic_packet(
            &mut capture,
            5,
            &tcp_packet(sequence, 50051, 0x18, &second_data),
        );

        let result = collect_http2_data_frames(&capture, 4096, 10, &[50051]).unwrap();
        assert_eq!(result.format, CaptureFormat::Classic);
        assert!(result.complete);
        assert_eq!(result.packets_processed, 6);
        assert_eq!(result.data_frames.len(), 3);
        assert_eq!(result.data_frames[0].http2_stream_id, 1);
        assert_eq!(result.data_frames[0].payload, &grpc_frame[..5]);
        assert_eq!(result.data_frames[1].http2_stream_id, 3);
        assert_eq!(result.data_frames[1].payload, other_grpc_frame);
        assert_eq!(result.data_frames[2].http2_stream_id, 1);
        assert_eq!(result.data_frames[2].payload, &grpc_frame[5..]);
        assert!(
            result.data_frames[0].capture_file_offset.is_some(),
            "unmapped DATA at TCP stream offset {}",
            result.data_frames[0].stream_offset
        );
        assert_eq!(result.grpc_messages.len(), 2);
        let message = result
            .grpc_messages
            .iter()
            .find(|message| message.http2_stream_id == 1)
            .unwrap();
        assert_eq!(message.payload, [0x0a, 5, b'h', b'e', b'l', b'l', b'o']);
        assert_eq!(
            message.tcp_stream_offset,
            result.data_frames[0].stream_offset
        );
        assert_eq!(message.packet_start, 2);
        assert_eq!(message.packet_end, 5);
        assert_eq!(message.timestamp_start_us, Some(2_000_000));
        assert_eq!(message.timestamp_end_us, Some(5_000_000));
        assert!(message.capture_file_offset.is_some());
        assert!(message.issue.is_none());
        let interleaved_message = result
            .grpc_messages
            .iter()
            .find(|message| message.http2_stream_id == 3)
            .unwrap();
        assert_eq!(interleaved_message.payload, [0x10, 7]);
        assert_eq!(interleaved_message.packet_start, 4);
        assert_eq!(interleaved_message.packet_end, 4);
        assert_eq!(interleaved_message.timestamp_start_us, Some(4_000_000));
        assert_eq!(interleaved_message.timestamp_end_us, Some(4_000_000));
        assert!(result.flow_issues.is_empty());

        let request = serde_json::json!({
            "input": "",
            "encoding": "auto",
            "framing": "auto",
            "language": "en",
            "captureBase64": base64::engine::general_purpose::STANDARD.encode(&capture),
            "grpcPorts": "50051",
        });
        let response: serde_json::Value =
            serde_json::from_slice(&crate::process_json(&serde_json::to_vec(&request).unwrap()))
                .unwrap();
        assert_eq!(response["ok"], true);
        assert_eq!(response["capture"]["format"], "PCAP");
        assert_eq!(response["capture"]["grpcMessages"], 2);
        let hello_frame = response["frames"]
            .as_array()
            .unwrap()
            .iter()
            .find(|frame| frame["source"]["http2StreamId"] == 1)
            .unwrap();
        assert_eq!(hello_frame["rows"][0]["value"], "hello");
        assert!(hello_frame["source"]["captureFileOffset"].is_number());
    }

    #[test]
    fn does_not_decode_compressed_or_incomplete_grpc_messages() {
        let frames = [
            Http2DataFrame {
                tcp_stream_id: 1,
                direction: "10.0.0.1:40000 -> 10.0.0.2:50051".to_owned(),
                http2_stream_id: 1,
                flags: 0,
                payload: vec![1, 0, 0, 0, 2, 0x08, 1],
                stream_offset: 100,
                packet_index: 1,
                completion_packet_index: 1,
                timestamp_us: Some(1_000_000),
                completion_timestamp_us: Some(1_000_000),
                capture_file_offset: Some(128),
                capture_file_contiguous_bytes: 7,
            },
            Http2DataFrame {
                tcp_stream_id: 1,
                direction: "10.0.0.1:40000 -> 10.0.0.2:50051".to_owned(),
                http2_stream_id: 3,
                flags: 0,
                payload: vec![0, 0, 0, 0, 4, 0x0a],
                stream_offset: 200,
                packet_index: 2,
                completion_packet_index: 2,
                timestamp_us: Some(2_000_000),
                completion_timestamp_us: Some(2_000_000),
                capture_file_offset: Some(256),
                capture_file_contiguous_bytes: 6,
            },
        ];

        let (messages, complete, _) = assemble_grpc_frames(&frames);
        assert!(!complete);
        assert_eq!(messages.len(), 2);
        assert!(messages[0].compressed);
        assert!(messages[0].payload.is_empty());
        assert_eq!(
            messages[0].issue,
            Some("Compressed gRPC messages are not decoded locally")
        );
        assert_eq!(
            messages[1].issue,
            Some("Incomplete gRPC message at the end of the capture")
        );
        assert!(messages[1].payload.is_empty());
    }

    #[test]
    fn grpc_message_limit_caps_complete_and_incomplete_output() {
        let direction = "10.0.0.1:40000 -> 10.0.0.2:50051".to_owned();
        let mut frames = (0..128)
            .map(|index| Http2DataFrame {
                tcp_stream_id: 1,
                direction: direction.clone(),
                http2_stream_id: 1,
                flags: 0,
                payload: vec![0, 0, 0, 0, 0],
                stream_offset: index * 5,
                packet_index: index,
                completion_packet_index: index,
                timestamp_us: None,
                completion_timestamp_us: None,
                capture_file_offset: None,
                capture_file_contiguous_bytes: 0,
            })
            .collect::<Vec<_>>();
        frames.push(Http2DataFrame {
            tcp_stream_id: 1,
            direction,
            http2_stream_id: 3,
            flags: 0,
            payload: vec![0, 0, 0],
            stream_offset: 640,
            packet_index: 128,
            completion_packet_index: 128,
            timestamp_us: None,
            completion_timestamp_us: None,
            capture_file_offset: None,
            capture_file_contiguous_bytes: 0,
        });

        let (messages, complete, issue) = assemble_grpc_frames(&frames);
        assert!(!complete);
        assert_eq!(messages.len(), 128);
        assert_eq!(issue, Some("gRPC message count reached its resource limit"));
    }

    #[test]
    fn identifies_tls_without_dissection_or_decryption() {
        let mut capture = vec![
            0xd4, 0xc3, 0xb2, 0xa1, 0x02, 0x00, 0x04, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0x00, 0x04,
            0x00, 0x00, 0x01, 0, 0, 0,
        ];
        append_classic_packet(&mut capture, 1, &tcp_packet(1000, 443, 0x02, &[]));
        append_classic_packet(
            &mut capture,
            2,
            &tcp_packet(1001, 443, 0x18, &[0x16, 0x03, 0x03, 0, 4, 1, 0, 0, 0]),
        );

        let result = collect_http2_data_frames(&capture, 4096, 10, &[50051]).unwrap();
        assert!(result.complete);
        assert!(result.data_frames.is_empty());
        assert!(result.grpc_messages.is_empty());
        assert_eq!(result.tls_flows.len(), 1);
        assert_eq!(
            result.tls_flows[0].issue,
            "TLS-encrypted traffic was detected and was not decrypted"
        );
    }

    #[test]
    fn sequence_quality_ignores_exact_duplicates_and_flags_gaps_or_conflicts() {
        let key = FlowDirectionKey {
            tcp_stream_id: 1,
            source: "10.0.0.1".to_owned(),
            source_port: 40000,
            destination: "10.0.0.2".to_owned(),
            destination_port: 50051,
        };
        let first = [1, 2, 3];
        let after_gap = [6, 7];
        let conflict = [9, 9, 9];
        let mut flow = FlowProgress::new(key);
        flow.base_sequence = Some(100);
        flow.segments.push(SequenceSegment {
            sequence: 100,
            payload_file_offset: 0,
            payload: &first,
            packet_index: 0,
            timestamp_us: None,
        });
        flow.segments.push(SequenceSegment {
            sequence: 100,
            payload_file_offset: 0,
            payload: &first,
            packet_index: 1,
            timestamp_us: None,
        });
        flow.segments.push(SequenceSegment {
            sequence: 105,
            payload_file_offset: 5,
            payload: &after_gap,
            packet_index: 2,
            timestamp_us: None,
        });
        assert_eq!(flow.sequence_quality(), (true, false));

        flow.segments.push(SequenceSegment {
            sequence: 100,
            payload_file_offset: 0,
            payload: &conflict,
            packet_index: 3,
            timestamp_us: None,
        });
        assert_eq!(flow.sequence_quality(), (true, true));
    }

    fn append_classic_packet(capture: &mut Vec<u8>, seconds: u32, packet: &[u8]) {
        capture.extend_from_slice(&seconds.to_le_bytes());
        capture.extend_from_slice(&0u32.to_le_bytes());
        capture.extend_from_slice(&(packet.len() as u32).to_le_bytes());
        capture.extend_from_slice(&(packet.len() as u32).to_le_bytes());
        capture.extend_from_slice(packet);
    }

    fn http2_frame(frame_type: u8, flags: u8, stream_id: u32, payload: &[u8]) -> Vec<u8> {
        let length = payload.len() as u32;
        let mut frame = vec![
            (length >> 16) as u8,
            (length >> 8) as u8,
            length as u8,
            frame_type,
            flags,
        ];
        frame.extend_from_slice(&stream_id.to_be_bytes());
        frame.extend_from_slice(payload);
        frame
    }

    fn grpc_headers() -> Vec<u8> {
        let mut headers = vec![0x83, 0x86, 0x84, 0x00, 0x0c];
        headers.extend_from_slice(b"content-type");
        headers.push(0x10);
        headers.extend_from_slice(b"application/grpc");
        headers
    }

    fn tcp_packet(sequence: u32, destination_port: u16, flags: u8, payload: &[u8]) -> Vec<u8> {
        let total_length = (20 + 20 + payload.len()) as u16;
        let mut packet = vec![0; 12];
        packet.extend_from_slice(&0x0800u16.to_be_bytes());
        packet.extend_from_slice(&[0x45, 0]);
        packet.extend_from_slice(&total_length.to_be_bytes());
        packet.extend_from_slice(&[0, 1, 0x40, 0, 64, 6, 0, 0]);
        packet.extend_from_slice(&[10, 0, 0, 1, 10, 0, 0, 2]);
        packet.extend_from_slice(&40000u16.to_be_bytes());
        packet.extend_from_slice(&destination_port.to_be_bytes());
        packet.extend_from_slice(&sequence.to_be_bytes());
        packet.extend_from_slice(&0u32.to_be_bytes());
        packet.extend_from_slice(&[0x50, flags]);
        packet.extend_from_slice(&65535u16.to_be_bytes());
        packet.extend_from_slice(&[0, 0, 0, 0]);
        packet.extend_from_slice(payload);
        packet
    }
}
