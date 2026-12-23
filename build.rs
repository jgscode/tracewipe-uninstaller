// Só a janela gráfica de release pede elevação. O servidor MCP e os testes não podem
// exigir, senão o agente (ou o `cargo test`) falha ao iniciá-los com o erro 740.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/limpatotal.ico");
    // Apenas o ícone: o manifesto é definido abaixo, pelo linker.
    winresource::WindowsResource::new()
        .set_icon("assets/limpatotal.ico")
        .compile_for("limpatotal")
        .expect("falha ao embutir o ícone");
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rustc-link-arg-bin=limpatotal=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=limpatotal=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'"
        );
    }
}
