fn main() -> std::process::ExitCode {
    dutchman::cli::run(std::env::args_os().collect())
}
