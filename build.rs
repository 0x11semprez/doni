fn main() {
    println!("cargo:rerun-if-changed=cpp/");

    let cpp_dir = std::path::Path::new("cpp/effects");
    if !cpp_dir.exists() {
        return;
    }

    let cpp_files: Vec<_> = std::fs::read_dir(cpp_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|ext| ext == "cpp" || ext == "cc" || ext == "cxx")
        })
        .map(|e| e.path())
        .collect();

    if cpp_files.is_empty() {
        return;
    }

    let mut build = cc::Build::new();
    build.cpp(true).include("cpp/include").opt_level(2);

    for file in &cpp_files {
        build.file(file);
    }

    build.compile("doni_effects");
}
