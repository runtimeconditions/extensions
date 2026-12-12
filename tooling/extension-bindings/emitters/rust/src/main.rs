//! The `runtimeconditions-binding-emitter-rust` command.

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let code = runtimeconditions_binding_emitter_rust::cli::run(
        &arguments,
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    );
    std::process::exit(code);
}
