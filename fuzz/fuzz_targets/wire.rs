#![no_main]

use base64::{Engine as _, engine::general_purpose::STANDARD};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let input = STANDARD.encode(data);
    let request = format!(
        r#"{{"input":"{input}","encoding":"base64","framing":"auto","language":"en"}}"#
    );
    let _ = grpc_toolset_local_wire::process_json(request.as_bytes());
});
