fn main() {
    println!("cargo:rerun-if-changed=assets/bridge.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/bridge.ico")
            .set("FileDescription", "DualSense Bridge")
            .set("ProductName", "DualSense Bridge")
            .compile()
            .expect("Embed the application icon");
    }
}
