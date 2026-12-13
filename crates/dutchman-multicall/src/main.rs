fn main() -> std::process::ExitCode {
    let (program, args) = dutchman_multicall::dispatch(std::env::args_os().collect());
    dutchman_multicall::run(program, args)
}
