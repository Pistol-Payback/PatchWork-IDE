//! `pw-pack-rust`: serve the language-pack protocol on stdin/stdout.

fn main() {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    if let Err(e) = pw_pack_rust::rpc::serve(stdin.lock(), stdout.lock()) {
        eprintln!("pw-pack-rust: {e}");
        std::process::exit(1);
    }
}
