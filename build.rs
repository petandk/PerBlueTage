//! Asks Windows for the modern look of standard controls (slider, message boxes).
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-link-arg-bin=PerBlueTage=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bin=PerBlueTage=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' \
         version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
    );
}
