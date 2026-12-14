fn main() {
    println!("cargo:rerun-if-changed=icons");
    println!("cargo:rerun-if-changed=../../release-version.txt");
    let version = std::fs::read_to_string("../../release-version.txt")
        .expect("release-version.txt не найден")
        .trim()
        .to_owned();
    println!("cargo:rustc-env=GMFN_RELEASE_VERSION={version}");
    tauri_build::build();
}
