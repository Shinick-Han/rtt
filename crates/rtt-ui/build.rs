//! Build script compiling the Slint UI definition with the adaptive `fluent` style.

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    if let Err(err) = slint_build::compile_with_config("ui/main.slint", config) {
        panic!("failed to compile ui/main.slint: {err}");
    }
}
