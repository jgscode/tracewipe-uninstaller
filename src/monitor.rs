//! Monitor opcional: fotografa pastas e registro antes e depois de uma instalação.
use crate::inventory::{App, RegPath, UNINSTALL, views};
use crate::{sys, uninstall};
use crate::protect::{is_within, norm};
use crate::remove::Target;
use crate::scan::{self, Confidence, Residue};
use crate::sys::env_path;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Write;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Default)]
pub struct Snapshot {
    /// Distingue um monitoramento do seguinte.
    id: u128,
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
    let id = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    Snapshot { id, items }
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

fn pending(root: &Path) -> PathBuf {
    root.join("monitor-antes.json")
}

/// Recusa um segundo monitoramento: o menu de contexto pode abrir outra janela.
pub fn start(root: &Path) -> Result<u128, String> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(pending(root))
        .map_err(|_| "já há um monitoramento em andamento; conclua ou descarte".to_string())?;
    let before = snapshot();
    let json = serde_json::to_vec(&before).map_err(|e| e.to_string())?;
    file.write_all(&json).map_err(|e| e.to_string())?;
    Ok(before.id)
}

/// O monitoramento `id` ainda é o que está em andamento?
fn current(root: &Path, id: u128) -> bool {
    std::fs::read(pending(root))
        .ok()
        .and_then(|b| serde_json::from_slice::<Snapshot>(&b).ok())
        .is_some_and(|s| s.id == id)
}

/// Conclui o monitoramento `id` se um programa novo apareceu.
fn finish_if_installed(root: &Path, id: u128) -> Result<Option<(String, usize)>, String> {
    if !current(root, id) {
        return Ok(None); // a pessoa já concluiu ou descartou
    }
    let created = changes(root)?;
    let Some(name) = new_program(&created) else { return Ok(None) };
    save(root, &name, &created)?;
    Ok(Some((name, created.len())))
}

pub fn running(root: &Path) -> bool {
    pending(root).is_file()
}

pub fn cancel(root: &Path) -> Result<(), String> {
    std::fs::remove_file(pending(root)).map_err(|e| e.to_string())
}

/// Nome do primeiro programa registrado entre os itens novos.
fn new_program(created: &[Target]) -> Option<String> {
    let prefix = format!(r"{}\", UNINSTALL.to_lowercase());
    created.iter().find_map(|t| match t {
        Target::Key(k) if k.path.to_lowercase().starts_with(&prefix) => {
            Some(k.string("DisplayName")).filter(|n| !n.is_empty())
        }
        _ => None,
    })
}

fn changes(root: &Path) -> Result<Vec<Target>, String> {
    let bytes = std::fs::read(pending(root)).map_err(|_| "nenhum monitoramento em andamento".to_string())?;
    let before: Snapshot = serde_json::from_slice(&bytes).map_err(|e| format!("fotografia incompleta, descarte: {e}"))?;
    Ok(diff(&before, &snapshot()))
}

fn save(root: &Path, name: &str, created: &[Target]) -> Result<(), String> {
    let dir = root.join("monitor");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe: String = name.chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).take(60).collect();
    let record = Record { name: name.into(), created: created.to_vec() };
    let json = serde_json::to_vec_pretty(&record).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{}.json", safe.trim())), json).map_err(|e| e.to_string())?;
    cancel(root)
}

/// Encerra o monitoramento e grava o que foi criado. Sem nome, usa o do programa novo.
pub fn finish(root: &Path, name: &str) -> Result<(String, Vec<Target>), String> {
    let created = changes(root)?;
    let name = match name.trim() {
        "" => new_program(&created).unwrap_or_else(|| "Instalação monitorada".into()),
        n => n.to_string(),
    };
    save(root, &name, &created)?;
    Ok((name, created))
}

/// Comando para um instalador escolhido pela pessoa.
fn installer_command(installer: &Path) -> Result<Command, String> {
    let extension = installer.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if !installer.is_file() || !["exe", "msi"].contains(&extension.as_str()) {
        return Err(format!("instalador inválido: {}", installer.display()));
    }
    let mut command = if extension == "msi" {
        let mut c = Command::new(sys::windir().join(r"System32\msiexec.exe"));
        c.arg("/i").arg(installer);
        c
    } else {
        Command::new(installer)
    };
    if let Some(dir) = installer.parent() {
        command.current_dir(dir);
    }
    Ok(command)
}

/// Fotografa, executa o instalador e espera. Conclui sozinho se um programa novo aparecer;
/// `None` deixa o monitoramento aberto para a pessoa concluir ou descartar.
pub fn run_installer(root: &Path, installer: &Path) -> Result<Option<(String, usize)>, String> {
    let command = installer_command(installer)?;
    let id = start(root)?;
    if let Err(e) = uninstall::wait_tree(command) {
        if !current(root, id) {
            return Ok(None); // o tempo esgotou depois de a pessoa já ter encerrado
        }
        // Um instalador que nem abriu não deixa monitoramento pendente.
        if e.kind() != std::io::ErrorKind::Other {
            cancel(root)?;
        }
        return Err(format!("instalador: {e}"));
    }
    finish_if_installed(root, id)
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
            // Classes criadas no período podem ser de outro processo: só a varredura, que exige
            // um comando dentro da pasta do programa, as oferece.
            let class = matches!(&target, Target::Key(k) if k.path.to_lowercase().starts_with(r"software\classes"));
            if class || residues.iter().any(|r| r.target == target) || !scan::removable(&target, others) {
                continue;
            }
            // Outros processos também escrevem durante a instalação: nunca vem pré-marcado.
            let user_data = matches!(&target, Target::Path(p)
                if ["APPDATA", "LOCALAPPDATA"].iter().filter_map(|v| env_path(v)).any(|b| is_within(p, &b)));
            let keep = scan::is_project(&target);
            residues.push(Residue {
                keep,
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
    fn refuses_second_monitor_and_bad_installer() {
        let root = std::env::temp_dir().join(format!("lt-monitor-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(pending(&root), "").unwrap();
        assert!(start(&root).is_err());
        cancel(&root).unwrap();
        assert!(run_installer(&root, &root.join("nao-existe.exe")).is_err());
        assert!(!running(&root));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Instalador falso: cria pasta e chave em HKCU e deve ser reconhecido sozinho.
    #[test]
    fn monitors_a_fake_installer() {
        use crate::inventory::Hive;
        let name = format!("LtInstalado{}", std::process::id());
        let local = sys::env_path("LOCALAPPDATA").unwrap();
        let root = local.join(format!("{name}-dados"));
        let installed = local.join("Programs").join(&name);
        std::fs::create_dir_all(&root).unwrap();
        let key = RegPath::new(Hive::Hkcu, false, format!(r"{UNINSTALL}\{name}"));
        // O .cmd faz o papel do instalador; run_installer só aceita .exe/.msi, então usa as partes.
        let script = root.join("instalar.cmd");
        std::fs::write(
            &script,
            format!("@echo off\r\nmkdir \"{}\"\r\nreg add \"HKCU\\{}\" /v DisplayName /d {name} /f\r\n", installed.display(), key.path),
        )
        .unwrap();
        start(&root).unwrap();
        let mut command = Command::new(sys::windir().join(r"System32\cmd.exe"));
        command.arg("/c").arg(&script);
        uninstall::wait_tree(command).unwrap();
        let (found, created) = finish(&root, "").unwrap();
        let _ = key.root().delete_subkey_all(&key.path);
        std::fs::remove_dir_all(&installed).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
        assert!(created.contains(&Target::Path(installed)), "{created:?}");
        assert!(created.contains(&Target::Key(key)), "{created:?}");
        // Outra instalação real pode ocorrer em paralelo; o nosso programa tem de estar entre os novos.
        assert!(!found.is_empty());
    }

    #[test]
    fn old_wait_leaves_the_next_monitor_alone() {
        let root = std::env::temp_dir().join(format!("lt-antigo-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let first = start(&root).unwrap();
        cancel(&root).unwrap();
        let second = start(&root).unwrap();
        assert_ne!(first, second);
        assert_eq!(finish_if_installed(&root, first), Ok(None));
        assert!(current(&root, second));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn diff_reports_only_topmost_new_items() {
        let path = |p: &str| Target::Path(p.into());
        let before = Snapshot { id: 0, items: vec![path(r"C:\a\velho")] };
        let after = Snapshot { id: 0, items: vec![path(r"C:\a\velho"), path(r"C:\a\novo"), path(r"C:\a\novo\dentro")] };
        assert_eq!(diff(&before, &after), vec![path(r"C:\a\novo")]);
    }
}
