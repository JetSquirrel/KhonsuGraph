//! The `khonsu` command: KhonsuGraph without its window, for agents and scripts.

fn main() {
    std::process::exit(khonsu_cli::run(std::env::args_os().skip(1)));
}
