use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use sha2::Digest;

fn main() {
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=Cargo.lock");
    println!("cargo:rerun-if-env-changed=GRPC_TOOLSET_LOCAL_WIRE_WASM");

    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set"));

    let runtime_script = find_runtime_script();
    println!("cargo:rerun-if-changed={}", runtime_script.display());

    let bytes = fs::read(&runtime_script).unwrap_or_else(|error| {
        panic!(
            "failed to read Topcoat runtime script {}: {error}",
            runtime_script.display()
        )
    });
    let digest = sha2::Sha256::digest(&bytes);
    let hash = digest
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    let file = format!("topcoat-{}.js", &hash[..16]);

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo"));
    fs::copy(&runtime_script, out_dir.join("topcoat-runtime.js")).unwrap_or_else(|error| {
        panic!(
            "failed to copy Topcoat runtime script to {}: {error}",
            out_dir.display()
        )
    });

    println!("cargo:rustc-env=TOPCOAT_RUNTIME_ASSET_FILE={file}");
    println!("cargo:rustc-env=TOPCOAT_RUNTIME_ASSET_HASH={hash}");
    build_local_wire_wasm(&manifest_dir, &out_dir);
}

fn build_local_wire_wasm(manifest_dir: &Path, out_dir: &Path) {
    let wasm_files = [
        "local-wire-wasm/Cargo.toml",
        "local-wire-wasm/Cargo.lock",
        "local-wire-wasm/src/lib.rs",
        "local-wire-wasm/src/i18n.rs",
        "local-wire-wasm/src/pcap.rs",
        "local-wire-wasm/src/pb/mod.rs",
        "src/pb/codec.rs",
        "src/pb/frame.rs",
        "src/pb/limits.rs",
        "src/pb/wire.rs",
    ];
    for file in wasm_files {
        println!(
            "cargo:rerun-if-changed={}",
            manifest_dir.join(file).display()
        );
    }

    let artifact = out_dir.join("local-wire.wasm");
    let setting = env::var("GRPC_TOOLSET_LOCAL_WIRE_WASM").ok();
    if setting.as_deref() == Some("0") {
        fs::write(&artifact, b"")
            .unwrap_or_else(|error| panic!("failed to write disabled local WASM marker: {error}"));
        println!("cargo:rustc-env=LOCAL_WIRE_WASM_AVAILABLE=false");
        return;
    }
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let target_libdir = Command::new(rustc)
        .args([
            "--print",
            "target-libdir",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| PathBuf::from(String::from_utf8_lossy(&output.stdout).trim()));
    let target_installed = target_libdir
        .as_deref()
        .and_then(|directory| fs::read_dir(directory).ok())
        .is_some_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with("libstd-"))
        });

    if !target_installed {
        if matches!(setting.as_deref(), Some("1" | "true")) {
            panic!(
                "GRPC_TOOLSET_LOCAL_WIRE_WASM is enabled, but wasm32-unknown-unknown is not installed; run rustup target add wasm32-unknown-unknown"
            );
        }
        fs::write(&artifact, []).unwrap_or_else(|error| {
            panic!("failed to write unavailable local WASM marker: {error}")
        });
        println!(
            "cargo:warning=wasm32-unknown-unknown is not installed; local wire processing will be unavailable"
        );
        println!("cargo:rustc-env=LOCAL_WIRE_WASM_AVAILABLE=false");
        return;
    }

    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let target_dir = out_dir.join("local-wire-target");
    let manifest = manifest_dir.join("local-wire-wasm/Cargo.toml");
    let output = Command::new(cargo)
        .args(["build", "--release", "--target", "wasm32-unknown-unknown"])
        .arg("--manifest-path")
        .arg(&manifest)
        .arg("--target-dir")
        .arg(&target_dir)
        .current_dir(manifest_dir)
        .output()
        .unwrap_or_else(|error| panic!("failed to build local wire WASM: {error}"));
    if !output.status.success() {
        panic!(
            "failed to build local wire WASM: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let built_artifact =
        target_dir.join("wasm32-unknown-unknown/release/grpc_toolset_local_wire.wasm");
    fs::copy(&built_artifact, &artifact).unwrap_or_else(|error| {
        panic!(
            "failed to embed local wire WASM from {}: {error}",
            built_artifact.display()
        )
    });
    println!("cargo:rustc-env=LOCAL_WIRE_WASM_AVAILABLE=true");
}

fn find_runtime_script() -> PathBuf {
    let manifest_dir = env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is set");
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args(["metadata", "--format-version", "1"])
        .current_dir(&manifest_dir)
        .output()
        .unwrap_or_else(|error| panic!("failed to run cargo metadata: {error}"));

    if !output.status.success() {
        panic!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let metadata: serde_json::Value = serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("failed to parse cargo metadata: {error}"));
    let manifest = metadata["packages"]
        .as_array()
        .and_then(|packages| {
            packages.iter().find_map(|package| {
                (package["name"].as_str() == Some("topcoat-runtime"))
                    .then(|| package["manifest_path"].as_str())
                    .flatten()
            })
        })
        .map(PathBuf::from)
        .unwrap_or_else(|| panic!("cargo metadata did not contain topcoat-runtime"));
    let runtime_script = manifest
        .parent()
        .expect("topcoat-runtime manifest has a parent")
        .join("browser/dist/index.js");

    if !Path::new(&runtime_script).is_file() {
        panic!(
            "Topcoat runtime script does not exist at {}",
            runtime_script.display()
        );
    }

    runtime_script
}
