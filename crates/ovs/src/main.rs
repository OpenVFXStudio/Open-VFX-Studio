//! `ovs`: see [`ovs::cli`].
fn main() {
    ovs::disable_stdio_inheritance();
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let code = rt.block_on(ovs::cli::main_with(std::env::args_os().collect()));
    ovs_core::before_exit();
    // Exit without dropping the runtime: a blocking stdin reader (MCP over stdio) would hold its shutdown.
    std::process::exit(code);
}
