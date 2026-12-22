use hamownia_infrastructure::serial::SystemPorts;
use std::process::ExitCode;

fn main() -> ExitCode {
    hamownia_cli::run(&SystemPorts)
}
