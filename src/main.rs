mod core;
mod native_sdk;
mod plugins;
mod rpc;

fn main() {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_target(false)
        .init();

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("ballista-core {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--describe") {
        let mut srv = rpc::CoreRpcServer::new();
        let resp = srv.handle(rpc::CoreRpcRequest::Describe);
        println!("{}", serde_json::to_string_pretty(&resp).unwrap_or_default());
        return;
    }

    rpc::run_rpc_stdio();
}
