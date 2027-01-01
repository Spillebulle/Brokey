fn main() {
    // brokey.exe is the setup program too, and that is started from the folder
    // downloads land in. Windows looks for the libraries a program names
    // beside the program first, so one left there under the right name would
    // be loaded into setup. 0x800 is LOAD_LIBRARY_SEARCH_SYSTEM32: the ones it
    // names come from System32 and nowhere else.
    // packaging/windows/check-runtime.py reads it back out of what was built.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
    tauri_build::build()
}
