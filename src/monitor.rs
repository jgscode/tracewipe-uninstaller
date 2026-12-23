//! Monitor opcional: fotografa pastas e registro antes e depois de uma instalação.
use crate::inventory::{App, RegPath, UNINSTALL, views};
use crate::protect::{is_within, norm};
use crate::remove::Target;
use crate::scan::{self, Confidence, Residue};
use crate::sys::env_path;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Default)]
pub struct Snapshot {
    items: Vec<Target>,
}

#[derive(Serialize, Deserialize)]
struct Record {
    name: String,
    created: Vec<Target>,
}

pub fn snapshot() -> Snapshot {
    let mut items = Vec::new();
    let mut bases: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "ProgramData", "LOCALAPPDATA", "APPDATA"]
        .iter()
        .filter_map(|v| env_path(v))
        .collect();
    bases.extend(scan::shortcut_dirs());
    // Dois níveis: pega também um produto novo dentro da pasta de um fabricante já existente.
    for base in bases {
        for child in scan::children(&base) {
            if child.is_dir() && !crate::protect::is_reparse(&child) {
                items.extend(scan::children(&child).into_iter().map(Target::Path));
            }
            items.push(Target::Path(child));
        }
    }
    for (hive, wow32) in views() {
        let software = RegPath::new(hive, wow32, "SOFTWARE");
        for sub in software.subkeys() {
            let key = software.child(&sub);
            items.extend(key.subkeys().iter().map(|s| Target::Key(key.child(s))));
            items.push(Target::Key(key));
        }
        let uninstall = RegPath::new(hive, wow32, UNINSTALL);
        items.extend(uninstall.subkeys().iter().map(|s| Target::Key(uninstall.child(s))));
        let run = RegPath::new(hive, wow32, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run");
        if let Ok(handle) = run.open(winreg::enums::KEY_READ) {
            items.extend(
                handle.enum_values().filter_map(Result::ok).map(|(name, _)| Target::Value { key: run.clone(), name }),
            );
        }
    }
    items.extend(scan::services().into_iter().map(|(n, _)| Target::Service(n)));
    items.extend(scan::tasks().into_iter().map(|(n, _)| Target::Task(n)));
    if let Some(temp) = env_path("LOCALAPPDATA").map(|l| l.join("Temp")) {
        items.retain(|t| !matches!(t, Target::Path(p) if is_within(p, &temp)));
    }
    Snapshot { items }
}

fn id(t: &Target) -> String {
    t.to_string().to_lowercase()
}

/// Itens novos, sem repetir o que já está dentro de uma pasta ou chave nova.
pub fn diff(before: &Snapshot, after: &Snapshot) -> Vec<Target> {
    let old: HashSet<String> = before.items.iter().map(id).collect();
    let new: Vec<&Target> = after.items.iter().filter(|t| !old.contains(&id(t))).collect();
    let covered = |t: &Target| {
        new.iter().any(|other| match (t, *other) {
            (Target::Path(a), Target::Path(b)) => norm(a) != norm(b) && is_within(a, b),
            (Target::Key(a), Target::Key(b)) => {
                a.hive == b.hive && a.wow32 == b.wow32 && is_within(Path::new(&a.path), Path::new(&b.path)) && a != b
            }
            _ => false,
        })
    };
    new.iter().filter(|t| !covered(t)).map(|t| (*t).clone()).collect()
}

pub fn start(root: &Path) -> Result<(), String> {
    let json = serde_json::to_vec(&snapshot()).map_err(|e| e.to_string())?;
    std::fs::write(root.join("monitor-antes.json"), json).map_err(|e| e.to_string())
}

pub fn running(root: &Path) -> bool {
    root.join("monitor-antes.json").is_file()
}

/// Encerra o monitoramento e grava o que foi criado.
pub fn finish(root: &Path, name: &str) -> Result<Vec<Target>, String> {
    let file = root.join("monitor-antes.json");
    let bytes = std::fs::read(&file).map_err(|_| "nenhum monitoramento em andamento".to_string())?;
    let before: Snapshot = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    let created = diff(&before, &snapshot());
    let dir = root.join("monitor");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe: String = name.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).take(60).collect();
    let record = Record { name: name.into(), created: created.clone() };
    let json = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{}.json", safe.trim())), json).map_err(|e| e.to_string())?;
    std::fs::remove_file(file).map_err(|e| e.to_string())?;
    Ok(created)
}

/// Acrescenta à varredura o que o monitor viu na instalação deste programa.
pub fn merge(root: &Path, app: &App, others: &[App], residues: &mut Vec<Residue>) {
    let name = scan::simplify(&app.name);
    for file in scan::children(&root.join("monitor")) {
        let Ok(bytes) = std::fs::read(file) else { continue };
        let Ok(record) = serde_json::from_slice::<Record>(&bytes) else { continue };
        let installed_it = app.key.as_ref().is_some_and(|k| record.created.contains(&Target::Key(k.clone())));
        let same_name = name.len() >= 3 && scan::simplify(&record.name) == name;
        if !installed_it && !same_name {
            continue;
        }
        for target in record.created {
            if residues.iter().any(|r| r.target == target) || !scan::removable(&target, others) {
                continue;
            }
            // Outros processos também escrevem durante a instalação: nunca vem pré-marcado.
            let user_data = matches!(&target, Target::Path(p)
                if ["APPDATA", "LOCALAPPDATA"].iter().filter_map(|v| env_path(v)).any(|b| is_within(p, &b)));
            residues.push(Residue {
                target,
                evidence: format!("criado durante a instalação monitorada \"{}\"", record.name),
                confidence: Confidence::Medium,
                user_data,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_reports_only_topmost_new_items() {
        let path = |p: &str| Target::Path(p.into());
        let before = Snapshot { items: vec![path(r"C:\a\velho")] };
        let after = Snapshot { items: vec![path(r"C:\a\velho"), path(r"C:\a\novo"), path(r"C:\a\novo\dentro")] };
        assert_eq!(diff(&before, &after), vec![path(r"C:\a\novo")]);
    }
}
