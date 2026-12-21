fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=protos/rendezvous.proto");
    println!("cargo:rerun-if-changed=protos/message.proto");
    prost_build::compile_protos(
        &["protos/rendezvous.proto", "protos/message.proto"],
        &["protos/"],
    )?;
    Ok(())
}
