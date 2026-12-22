#[cfg(target_os = "linux")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> std::process::ExitCode {
    let (program, args) = dutchman_multicall::dispatch(std::env::args_os().collect());
    dutchman_multicall::run(program, args)
}
