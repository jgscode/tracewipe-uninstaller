//! Opção "Instalação Monitorada" no menu de contexto do Explorer para .exe e .msi.
use crate::inventory::{Hive, RegPath};
use std::path::Path;


const VERB: &str = "TraceWipe.Monitorar";
/// Verbo gravado com o nome anterior; é retirado quando o atual é ligado ou desligado.
const LEGACY_VERB: &str = "LimpaTotal.Monitorar";

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum State {
    Off,
    On,
    /// Ativado, mas apontando para outro executável (o app mudou de lugar).
    Stale,
}

fn verb_key(extension: &str, verb: &str) -> RegPath {
    RegPath::new(Hive::Hkcu, false, format!(r"SOFTWARE\Classes\SystemFileAssociations\{extension}\shell\{verb}"))
}

fn command_line(exe: &Path) -> String {
    format!("\"{}\" --monitorar \"%1\"", exe.display())
}

fn register(exe: &Path, verb: &str) -> std::io::Result<()> {
    for extension in [".exe", ".msi"] {
        let key = verb_key(extension, verb);
        let (handle, _) = key.root().create_subkey(&key.path)?;
        handle.set_value("MUIVerb", &"Instalação Monitorada")?;
        handle.set_value("Icon", &format!("\"{}\",0", exe.display()))?;
        handle.set_value("MultiSelectModel", &"Single")?;
        handle.create_subkey("command")?.0.set_value("", &command_line(exe))?;
    }
    Ok(())
}

fn unregister(verb: &str) -> std::io::Result<()> {
    for extension in [".exe", ".msi"] {
        let key = verb_key(extension, verb);
        if key.exists() {
            key.root().delete_subkey_all(&key.path)?;
        }
    }
    Ok(())
}

fn state_of(exe: &Path, verb: &str) -> State {
    let commands: Vec<String> =
        [".exe", ".msi"].iter().map(|e| verb_key(e, verb).child("command").string("")).collect();
    if commands.iter().all(String::is_empty) {
        State::Off
    } else if commands.iter().all(|c| *c == command_line(exe)) {
        State::On
    } else {
        State::Stale
    }
}

pub fn state(exe: &Path) -> State {
    match state_of(exe, VERB) {
        State::Off if state_of(exe, LEGACY_VERB) != State::Off => State::Stale,
        state => state,
    }
}

pub fn set_enabled(exe: &Path, enabled: bool) -> Result<(), String> {
    let result = if enabled { register(exe, VERB) } else { unregister(VERB) };
    result.and_then(|()| unregister(LEGACY_VERB)).map_err(|e| format!("menu de contexto: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use winreg::enums::KEY_READ;

    #[test]
    fn registers_and_removes_context_menu() {
        let verb = format!("TraceWipeTeste{}", std::process::id());
        let exe = Path::new(r"C:\Pasta Com Espaço\tracewipe.exe");
        assert_eq!(state_of(exe, &verb), State::Off);
        register(exe, &verb).unwrap();
        assert_eq!(state_of(exe, &verb), State::On);
        assert_eq!(state_of(Path::new(r"C:\outro.exe"), &verb), State::Stale);
        let key = verb_key(".msi", &verb);
        assert!(key.open(KEY_READ).is_ok());
        unregister(&verb).unwrap();
        assert_eq!(state_of(exe, &verb), State::Off);
        assert!(!key.exists());
    }
}
