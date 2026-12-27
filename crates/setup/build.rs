/// Gives the installer its icon, and says that it needs no administrator rights.
fn main() {
    println!("cargo:rerun-if-changed=../editor/assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let mut about = winresource::WindowsResource::new();
        about.set_icon("../editor/assets/icon.ico").set("ProductName", "Fantasy Map Maker").set("FileDescription", "Fantasy Map Maker Setup");
        about.set_manifest(r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
<trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo>
</assembly>"#);
        about.compile().expect("the installer's icon could not be added");
    }
}
