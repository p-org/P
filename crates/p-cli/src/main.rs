#![forbid(unsafe_code)]
//! Thin CLI entrypoint for P 4.0 (`p`).

fn main() {
    let code = p_driver::run_cli(std::env::args().skip(1));
    std::process::exit(code);
}
