// Só a janela gráfica de release pede elevação. O servidor MCP e os testes não podem
// exigir, senão o agente (ou o `cargo test`) falha ao iniciá-los com o erro 740.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/tracewipe.ico");
    // Apenas o ícone: o manifesto é definido abaixo, pelo linker.
    winresource::WindowsResource::new()
        .set_icon("assets/tracewipe.ico")
        .set("ProductName", "TraceWipe")
        .set("FileDescription", "TraceWipe - desinstalador para Windows")
        .set("CompanyName", "Jeferson G Silva")
        .set("LegalCopyright", "Copyright (c) 2026 Jeferson G Silva. Licença MIT.")
        .compile_for("tracewipe")
        .expect("falha ao embutir o ícone");
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rustc-link-arg-bin=tracewipe=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=tracewipe=/MANIFESTUAC:level='requireAdministrator' uiAccess='false'"
        );
    }
}
