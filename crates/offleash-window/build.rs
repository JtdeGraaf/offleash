use embed_resource::NONE;

fn main() {
    // Without this, a build keeps the old text after a change in the text files.
    println!("cargo::rerun-if-changed=locales");
    println!("cargo::rerun-if-changed=assets/icon");
    embed_resource::compile("assets/icon/offleash.rc", NONE)
        .manifest_optional()
        .expect("the icon can be put in the program");
}
