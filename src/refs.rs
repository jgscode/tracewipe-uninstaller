//! Registros que apontam para a pasta de um programa sem levar o nome dele.
use crate::inventory::{Hive, RegPath, views};
use crate::protect::{self, SHARED_CLASSES, is_within};
use crate::remove::Target;
use crate::scan::is_path_in;
use std::path::Path;

/// Protocolos, ProgIDs, verbos, `Applications` e CLSIDs que só executam arquivos da pasta.
pub fn classes(dir: &Path) -> Vec<RegPath> {
    let inside = |key: &RegPath| {
        let programs = protect::class_programs(key);
        !programs.is_empty() && programs.iter().all(|p| is_within(p, dir))
    };
    let children = |base: &RegPath| base.subkeys().into_iter().map(|n| base.child(&n)).collect::<Vec<_>>();
    let mut found = Vec::new();
    // ProgIDs são os mesmos nas visões de 32 e 64 bits; só `CLSID` é separado.
    for hive in [Hive::Hklm, Hive::Hkcu] {
        let root = RegPath::new(hive, false, r"SOFTWARE\Classes");
        let mut candidates: Vec<RegPath> =
            root.subkeys().into_iter().filter(|n| protect::own_class(n)).map(|n| root.child(&n)).collect();
        for class in SHARED_CLASSES {
            candidates.extend(children(&root.child(class).child("shell")));
        }
        candidates.extend(children(&root.child("Applications")));
        for extension in children(&root.child("SystemFileAssociations")) {
            candidates.extend(children(&extension.child("shell")));
        }
        found.extend(candidates.into_iter().filter(|k| inside(k)));
    }
    for (hive, wow32) in views() {
        let root = RegPath::new(hive, wow32, r"SOFTWARE\Classes\CLSID");
        found.extend(children(&root).into_iter().filter(|k| inside(k)));
    }
    found
}

/// Variáveis de ambiente que apontam para a pasta, e trechos dela no `PATH` e em outras listas.
pub fn environment(dir: &Path) -> Vec<Target> {
    let mut found = Vec::new();
    for key in protect::environment_keys() {
        let Ok(handle) = key.open(winreg::enums::KEY_READ) else { continue };
        for (name, _) in handle.enum_values().filter_map(Result::ok) {
            let text = key.string(&name);
            if text.contains(';') || name.eq_ignore_ascii_case("path") {
                let entries = text.split(';').filter(|e| is_path_in(e, dir));
                found.extend(entries.map(|e| Target::PathEntry { key: key.clone(), name: name.clone(), entry: e.into() }));
            } else if is_path_in(&text, dir) {
                found.push(Target::Value { key: key.clone(), name });
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_system_variables_whole() {
        let [user, machine] = protect::environment_keys();
        for name in ["Path", "TEMP", "ComSpec", "ProgramFiles(x86)"] {
            assert!(protect::check_value(&machine, name).is_err(), "{name}");
        }
        assert!(protect::check_value(&user, "LIMPATOTAL_INEXISTENTE").is_ok());
        assert!(protect::check_path_entry(&user, "Path", r"C:\Windows\System32").is_err());
        assert!(protect::check_path_entry(&user, "Path", r"D:\Apps\Exemplo").is_ok());
    }

    #[test]
    fn finds_and_guards_only_narrow_shapes() {
        let name = format!("limpatotal-teste-{}", std::process::id());
        let dir = std::env::temp_dir().join(&name);
        let root = RegPath::new(Hive::Hkcu, false, r"SOFTWARE\Classes");
        let protocol = root.child(&name);
        let (handle, _) = protocol.root().create_subkey(format!(r"{}\shell\open\command", protocol.path)).unwrap();
        handle.set_value("", &format!("\"{}\" \"%1\"", dir.join("x.exe").display())).unwrap();

        let found = classes(&dir);
        let guard = protect::check_key(&protocol, &[]);
        // Aponta para o Windows: deixa de poder sair.
        handle.set_value("", &r"C:\Windows\System32\notepad.exe %1").unwrap();
        let windows = protect::check_key(&protocol, &[]);
        root.root().delete_subkey_all(&protocol.path).unwrap();

        assert_eq!(found, [protocol]);
        assert!(guard.is_ok() && windows.is_err(), "{guard:?} {windows:?}");
        for kept in ["Directory", ".txt", "http", "txtfile", r"Directory\shell", r"Interface\{0}", r"CLSID"] {
            assert!(protect::check_key(&root.child(kept), &[]).is_err(), "{kept}");
        }
    }
}
