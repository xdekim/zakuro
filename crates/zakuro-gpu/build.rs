// MetalFX's frame interpolation is Objective-C, a lil file of it gets built in on macOS w/ the Vulkan renderer
fn main() {
    println!("cargo:rerun-if-changed=src/fx/metalfx.m");
    let macos = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos");
    if macos && std::env::var_os("CARGO_FEATURE_VULKAN").is_some() {
        cc::Build::new().file("src/fx/metalfx.m").flag("-fobjc-arc").flag("-mmacosx-version-min=11.0").compile("zakuro_metalfx");
        println!("cargo:rustc-link-lib=framework=Metal");
        println!("cargo:rustc-link-lib=framework=Foundation");
    }
}
