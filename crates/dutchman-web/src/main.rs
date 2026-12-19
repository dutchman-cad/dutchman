fn main() -> std::process::ExitCode {
    dutchman_web::entry::run(std::env::args_os().collect())
}
