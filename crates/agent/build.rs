//! Name, icon and credits shown in the Windows file properties.

fn main() {
    println!("cargo:rerun-if-changed=../../app/src-tauri/icons/icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../../app/src-tauri/icons/icon.ico")
        .set("ProductName", "JadaDev LL Receiver")
        .set("FileDescription", "JadaDev LL Receiver")
        .set("CompanyName", "JADOVEX")
        .set("LegalCopyright", "Made by JadaDev (JADOVEX)")
        .set("OriginalFilename", "LL_RDP.exe")
        .set("InternalName", "LL_RDP");
    res.compile().expect("the Windows SDK resource compiler is needed");
}
