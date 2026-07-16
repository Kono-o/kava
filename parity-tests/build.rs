use std::env;
use std::path::PathBuf;

fn main() {
    let lib_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("..")
        .join("cava-reference");

    // Build cavacore.c with fftw3
    let fftw = pkg_config::probe_library("fftw3").expect("libfftw3 not found");

    let mut build = cc::Build::new();
    build
        .file(lib_dir.join("cavacore.c"))
        .include(&lib_dir)
        .warnings(true);

    for path in &fftw.include_paths {
        build.include(path);
    }

    build.compile("cavacore");

    // Link fftw3
    println!("cargo:rustc-link-lib=fftw3");
    for path in &fftw.link_paths {
        println!("cargo:rustc-link-search=native={}", path.display());
    }

    // Generate bindings
    let bindings = bindgen::Builder::default()
        .header(lib_dir.join("cavacore.h").to_str().unwrap())
        .allowlist_function("cava_init")
        .allowlist_function("cava_execute")
        .allowlist_function("cava_destroy")
        .allowlist_type("cava_plan")
        .generate()
        .expect("Unable to generate bindings");

    let out_path = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings
        .write_to_file(out_path.join("bindings.rs"))
        .expect("Couldn't write bindings!");
}
