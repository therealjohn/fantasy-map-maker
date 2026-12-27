/// Gives the program its icon and name on Windows.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let mut about = winresource::WindowsResource::new();
        about.set_icon("assets/icon.ico").set("ProductName", "Fantasy Map Maker").set("FileDescription", "Fantasy Map Maker");
        about.compile().expect("the program's icon could not be added");
    }
}
