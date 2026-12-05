//! Compiles the GLSL shaders to SPIR-V with `glslc` (Vulkan SDK).
//! Finds it through `GLSLC`, then `VULKAN_SDK`, then `PATH`.

use std::path::PathBuf;
use std::process::Command;

fn glslc() -> PathBuf {
    if let Some(p) = std::env::var_os("GLSLC") {
        return p.into();
    }
    if let Some(sdk) = std::env::var_os("VULKAN_SDK") {
        let exe = if cfg!(windows) { "glslc.exe" } else { "glslc" };
        for dir in ["Bin", "bin"] {
            let p = PathBuf::from(&sdk).join(dir).join(exe);
            if p.is_file() {
                return p;
            }
        }
    }
    "glslc".into()
}

fn main() {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let glslc = glslc();
    println!("cargo:rerun-if-env-changed=GLSLC");
    println!("cargo:rerun-if-env-changed=VULKAN_SDK");
    println!("cargo:rerun-if-changed=shaders/common.glsl");
    for name in ["cull.comp", "draw.vert", "draw.task", "draw.mesh", "draw.frag", "shadow.frag", "sky.vert", "sky.frag"] {
        let src = PathBuf::from("shaders").join(name);
        println!("cargo:rerun-if-changed={}", src.display());
        let status = Command::new(&glslc)
            .args(["--target-env=vulkan1.3", "-O", "-o"])
            .arg(out.join(format!("{name}.spv")))
            .arg(&src)
            .status()
            .unwrap_or_else(|e| panic!("running {} ({e}); set GLSLC or VULKAN_SDK", glslc.display()));
        assert!(status.success(), "glslc failed on {name}");
    }
}
