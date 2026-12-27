//! Adaptateur du canal appairé. Une requête par processus, sans état global.
#![forbid(unsafe_code)]
#[cfg(unix)]
fn main() {
    penelope_companion::settings::rpc::serve_phone();
}
#[cfg(not(unix))]
fn main() {
    std::process::exit(1)
}
