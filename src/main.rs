fn main() -> anyhow::Result<()> {
    hambone_media_server::run_cli_with_args(std::env::args_os())
}
