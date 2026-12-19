// MetalFX's frame interpolation is Objective-C, a lil file of it gets built in on macOS w/ the Vulkan renderer
fn main() {
    println!("cargo:rerun-if-changed=src/fx/metalfx.m");
    let macos = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos");
    if macos && std::env::var_os("CARGO_FEATURE_VULKAN").is_some() {
        cc::Build::new().file("src/fx/metalfx.m").flag("-fobjc-arc").flag("-mmacosx-version-min=11.0").compile("zakuro_metalfx");
        println!("cargo:rustc-link-lib=framework=Metal");
        println!("cargo:rustc-link-lib=framework=Foundation");
        // its @available checks call into clang's runtime, which binaries linked w/o the default libs (the tests) lack
        let runtime = std::process::Command::new("xcrun").args(["clang", "--print-runtime-dir"]).output();
        if let Some(dir) = runtime.ok().filter(|out| out.status.success()).map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned()) {
            if std::path::Path::new(&dir).join("libclang_rt.osx.a").exists() {
                println!("cargo:rustc-link-search=native={dir}");
                println!("cargo:rustc-link-lib=static=clang_rt.osx");
            }
        }
    }
}
