//! Gives OpenSearch.exe its icon and the name that Windows shows for it.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/icon.ico");

    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "OpenSearch")
        .set("FileDescription", "OpenSearch")
        .compile()
        .expect("the icon should go into the program");
}
