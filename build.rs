fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=proto");
    tonic_prost_build::configure()
        .build_server(true)
        .build_client(false)
        .compile_protos(
            &["proto/coolercontrol/device_service/v1/device_service.proto"],
            &["proto"],
        )?;
    Ok(())
}
