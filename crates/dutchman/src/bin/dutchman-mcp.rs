fn main() -> std::process::ExitCode {
    dutchman::mcp_entry::run(std::env::args_os().collect())
}
