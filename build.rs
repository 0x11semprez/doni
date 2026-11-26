fn main() {
    println!("cargo:rerun-if-changed=cpp/");

    // Build gain effect as shared library for testing
    cc::Build::new()
        .cpp(true)
        .file("cpp/effects/gain.cpp")
        .include("cpp/include")
        .opt_level(2)
        .compile("doni_gain");
}
