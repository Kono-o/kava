use std::env;
use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let reference = manifest.join("..").join("cava-reference");
    let core = reference.join("cavacore.c");
    if !core.exists() {
        panic!(
            "{} not found. Clone the reference first:\n  \
             git clone --depth 1 https://github.com/karlstav/cava.git cava-reference",
            core.display()
        );
    }
    println!("cargo:rerun-if-changed={}", core.display());
    println!("cargo:rerun-if-changed={}", reference.join("cavacore.h").display());

    let fftw = pkg_config::probe_library("fftw3").expect("libfftw3 (fftw3 pkg-config) not found");

    let mut build = cc::Build::new();
    build.file(&core).include(&reference).warnings(false);
    // Keep IEEE semantics identical to a plain cava build: no fast-math, no FMA contraction.
    build.flag_if_supported("-ffp-contract=off");
    for path in &fftw.include_paths {
        build.include(path);
    }
    build.compile("cavacore");

    let bindings = bindgen::Builder::default()
        .header(reference.join("cavacore.h").to_str().unwrap())
        .allowlist_function("cava_init")
        .allowlist_function("cava_execute")
        .allowlist_function("cava_destroy")
        .allowlist_type("cava_plan")
        .generate()
        .expect("bindgen failed on cavacore.h");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings.write_to_file(out.join("bindings.rs")).expect("writing bindings");
}
