// Without this, a build keeps the old text after a change in the text files.
fn main() {
    println!("cargo::rerun-if-changed=locales");
}
