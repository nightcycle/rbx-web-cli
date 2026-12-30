//! The `rbx-web` binary. All logic lives in the library so it can be tested.

use std::process::ExitCode;

use rbx_web::env::DotEnv;
use rbx_web::http::{ReqwestTransport, SystemClock};

/// Room for the futures of a command. Windows gives the main thread 1 MB, which a debug build of
/// rollout, on the same library, has overflowed.
const STACK_BYTES: usize = 16 * 1024 * 1024;

fn main() -> ExitCode {
    let thread = std::thread::Builder::new()
        .name("rbx-web".to_owned())
        .stack_size(STACK_BYTES)
        .spawn(command);
    match thread.map(std::thread::JoinHandle::join) {
        Ok(Ok(code)) => code,
        Ok(Err(_)) => ExitCode::from(1),
        Err(error) => {
            eprintln!("error: cannot start the command's thread: {error}");
            ExitCode::from(1)
        }
    }
}

fn command() -> ExitCode {
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("error: cannot start the async runtime: {error}");
            return ExitCode::from(1);
        }
    };
    let user_agent = format!("rbx-web/{}", env!("CARGO_PKG_VERSION"));
    let transport = match ReqwestTransport::new(&user_agent, rbx_web::REQUEST_TIMEOUT) {
        Ok(transport) => transport,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::from(1);
        }
    };
    // A missing `.env` is fine. A variable set in the shell wins over it.
    let dot_env = DotEnv::read();
    let code = runtime.block_on(rbx_web_cli::run(
        std::env::args(),
        &|name: &str| dot_env.variable(name),
        transport,
        SystemClock::new(),
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    ));
    ExitCode::from(u8::try_from(code).unwrap_or(1))
}
