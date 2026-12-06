fn main() {
    println!(
        "ariad {} (protocol v{})",
        env!("CARGO_PKG_VERSION"),
        ariad_protocol::PROTOCOL_VERSION
    );
}
