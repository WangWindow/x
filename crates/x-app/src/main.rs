#![forbid(unsafe_code)]
#![doc = "x binary entry point."]

fn main() {
    let cli = x_app::Cli::parse_invocation();
    if let Err(error) = x_app::run(cli) {
        eprintln!("x: {error}");
        std::process::exit(1);
    }
}
