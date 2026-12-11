#![no_main]

use base64::{Engine as _, engine::general_purpose::STANDARD};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let capture = STANDARD.encode(data);
    let request = format!(
        r#"{{"input":"","encoding":"base64","framing":"raw","language":"en","captureBase64":"{capture}","grpcPorts":"50051"}}"#
    );
    let _ = grpc_toolset_local_wire::process_json(request.as_bytes());
});
