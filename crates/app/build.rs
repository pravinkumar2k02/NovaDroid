/// Puts the two files the program needs next to the built executable, which then works as its own portable folder.
fn copy_assets() {
    // OUT_DIR is somewhere under <target>\<profile>\build\; how deep depends on the version of cargo.
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR is set by cargo"));
    let build = out.ancestors().find(|folder| folder.file_name().is_some_and(|name| name == "build"));
    let Some(profile) = build.and_then(std::path::Path::parent) else { return };
    let assets = profile.join("assets");
    std::fs::create_dir_all(&assets).expect("the assets folder could not be created");
    for name in ["runtime-manifest.json", "nova-helper.jar"] {
        println!("cargo:rerun-if-changed=../../assets/{name}");
        std::fs::copy(format!("../../assets/{name}"), assets.join(name)).expect("an asset could not be copied");
    }
}

fn main() {
    copy_assets();
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=../../assets/novadroid.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("../../assets/novadroid.ico");
    resource.set_manifest_file("app.manifest");
    resource.set("ProductName", "NovaDroid Portable");
    resource.set("CompanyName", "NovaDroid");
    resource.set("FileDescription", "NovaDroid");
    resource.compile().expect("the icon and manifest could not be embedded");
}
