use embed_resource::NONE;

fn main() {
    // Without this, a build keeps the old text after a change in the text files.
    println!("cargo::rerun-if-changed=locales");
    println!("cargo::rerun-if-changed=assets/icon");
    embed_resource::compile("assets/icon/offleash.rc", NONE)
        .manifest_optional()
        .expect("the icon can be put in the program");
    make_room_to_draw();
}

/// A debug build needs more than the 1 MB that Windows gives a program, or it stops when a review opens.
fn make_room_to_draw() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo::rustc-link-arg-bins=/STACK:8388608");
    }
}
