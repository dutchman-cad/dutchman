#[cfg(all(target_os = "linux", target_env = "gnu", target_arch = "x86_64"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

fn main() -> std::process::ExitCode {
    let (program, args) = dutchman_multicall::dispatch(std::env::args_os().collect());
    dutchman_multicall::run(program, args)
}
