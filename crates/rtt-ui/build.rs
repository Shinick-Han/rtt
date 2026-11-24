//! Build script compiling the Slint UI definition with the `fluent-dark` style.

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    if let Err(err) = slint_build::compile_with_config("ui/main.slint", config) {
        panic!("failed to compile ui/main.slint: {err}");
    }
}
