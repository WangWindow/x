#![forbid(unsafe_code)]
#![doc = "x binary entry point."]

fn main() {
    let _ = x_app::logging::init();
    let cli = x_app::Cli::parse_invocation();
    if let Err(error) = x_app::run(cli) {
        x_app::logging::error(format_args!("command failed: {error}"));
        eprintln!("x: {error}");
        std::process::exit(1);
    }
    x_app::logging::info(format_args!("x finished"));
}
