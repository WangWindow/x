#![forbid(unsafe_code)]
#![doc = "x binary entry point."]

use clap::Parser;

fn main() {
    let cli = x_app::Cli::parse();
    if let Err(error) = x_app::run(cli) {
        eprintln!("x: {error}");
        std::process::exit(1);
    }
}
