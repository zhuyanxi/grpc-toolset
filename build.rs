use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use sha2::Digest;

fn main() {
    configure_icp();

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
}

fn configure_icp() {
    const ICP_ENV: &str = "GRPC_TOOLSET_ICP_NUMBER";

    println!("cargo:rerun-if-env-changed={ICP_ENV}");

    if env::var_os("CARGO_FEATURE_ICP").is_some() {
        let number = env::var(ICP_ENV)
            .ok()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| {
                panic!("feature `icp` requires the compile-time environment variable {ICP_ENV}")
            });

        println!("cargo:rustc-env={ICP_ENV}={number}");
    }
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
