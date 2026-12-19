// rust-embed requires its folder to exist at compile time. Create an empty
// `frontend/dist` so the backend builds before the frontend has been built.
fn main() {
    let dist = std::path::Path::new("../frontend/dist");
    if let Err(e) = std::fs::create_dir_all(dist) {
        println!("cargo:warning=could not create {}: {e}", dist.display());
    }
    println!("cargo:rerun-if-changed=../frontend/dist");
    println!("cargo:rerun-if-env-changed=CRAFTD_BUILD_VERSION");
    // `sqlx::migrate!` embeds the migrations; rebuild when they change.
    println!("cargo:rerun-if-changed=migrations");
}
