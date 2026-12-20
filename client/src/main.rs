//! The `desksteer` command: see the `cli` module of the library.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(desksteer::cli::run(&args));
}
