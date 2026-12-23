//! Único módulo que apaga ou altera. Grava o manifesto antes de mexer, para poder desfazer.
use crate::inventory::{App, RegPath};
use crate::protect;
use crate::sys::{self, system_exe, windir};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use winreg::enums::*;
use winreg::{RegKey, RegValue};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Target {
    Path(PathBuf),
    Key(RegPath),
    Value { key: RegPath, name: String },
    Service(String),
    Task(String),
    /// Uma pasta dentro de uma variável em lista, como o `PATH`.
    PathEntry { key: RegPath, name: String, entry: String },
}

impl std::fmt::Display for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Target::Path(p) => write!(f, "{}", p.display()),
            Target::Key(k) => write!(f, "{k}"),
            Target::Value { key, name } => write!(f, "{key} [{name}]"),
            Target::Service(s) => write!(f, "Serviço: {s}"),
            Target::Task(t) => write!(f, "Tarefa agendada: {t}"),
            Target::PathEntry { key, name, entry } => write!(f, "{key} [{name}] → entrada {entry}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Backup {
    Quarantine,
    RestorePoint,
    Both,
    /// Sem cópia: o que for removido não volta.
    #[default]
    None,
}

impl Backup {
    pub fn quarantines(self) -> bool {
        matches!(self, Backup::Quarantine | Backup::Both)
    }

    fn restore_point(self) -> bool {
        matches!(self, Backup::RestorePoint | Backup::Both)
    }
}

#[derive(Serialize, Deserialize)]
pub struct RegTree {
    values: Vec<(String, u32, Vec<u8>)>,
    keys: Vec<(String, RegTree)>,
}

fn reg_type(n: u32) -> RegType {
    [REG_SZ, REG_EXPAND_SZ, REG_BINARY, REG_DWORD, REG_DWORD_BIG_ENDIAN, REG_LINK, REG_MULTI_SZ,
     REG_RESOURCE_LIST, REG_FULL_RESOURCE_DESCRIPTOR, REG_RESOURCE_REQUIREMENTS_LIST, REG_QWORD]
        .into_iter()
        .find(|t| t.clone() as u32 == n)
        .unwrap_or(REG_NONE)
}

fn same_entry(a: &str, b: &str) -> bool {
    let norm = |s: &str| protect::norm(Path::new(s.trim().trim_matches('"')));
    norm(a) == norm(b)
}

/// A lista sem a pasta, com os outros trechos intactos. `None` se ela não estiver lá.
fn without_entry(list: &str, entry: &str) -> Option<String> {
    let kept: Vec<&str> = list.split(';').filter(|s| s.trim().is_empty() || !same_entry(s, entry)).collect();
    (kept.len() < list.split(';').count()).then(|| kept.join(";"))
}

/// A lista com a pasta no fim. `None` se ela já estiver lá.
fn with_entry(list: &str, entry: &str) -> Option<String> {
    if list.split(';').any(|s| same_entry(s, entry)) {
        return None;
    }
    let list = list.trim_end_matches(';');
    Some(if list.is_empty() { entry.to_string() } else { format!("{list};{entry}") })
}

/// Regrava o texto no tipo original: trocar `REG_EXPAND_SZ` por `REG_SZ` quebraria os `%VAR%`.
fn set_text(key: &RegKey, name: &str, vtype: RegType, text: &str) -> io::Result<()> {
    let bytes: Vec<u8> = text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect();
    key.set_raw_value(name, &RegValue { bytes: bytes.into(), vtype })
}

/// Avisa os programas abertos de que as variáveis mudaram.
fn announce_environment() {
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let text = sys::wide("Environment");
    unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, text.as_ptr() as isize, SMTO_ABORTIFHUNG, 2000, std::ptr::null_mut());
    }
}

fn touches_environment(key: &RegPath) -> bool {
    protect::environment_keys().iter().any(|k| k.hive == key.hive && k.path.eq_ignore_ascii_case(&key.path))
}

fn export(key: &RegKey, view: u32) -> io::Result<RegTree> {
    let mut tree = RegTree { values: Vec::new(), keys: Vec::new() };
    for value in key.enum_values() {
        let (name, v) = value?;
        tree.values.push((name, v.vtype.clone() as u32, v.bytes.into_owned()));
    }
    for name in key.enum_keys() {
        let name = name?;
        let sub = key.open_subkey_with_flags(&name, KEY_READ | view)?;
        let child = export(&sub, view)?;
        tree.keys.push((name, child));
    }
    Ok(tree)
}

fn set_raw(key: &RegKey, name: &str, vtype: u32, bytes: &[u8]) -> io::Result<()> {
    key.set_raw_value(name, &RegValue { bytes: bytes.to_vec().into(), vtype: reg_type(vtype) })
}

fn import(key: &RegKey, tree: &RegTree, view: u32) -> io::Result<()> {
    for (name, vtype, bytes) in &tree.values {
        set_raw(key, name, *vtype, bytes)?;
    }
    for (name, child) in &tree.keys {
        let (sub, _) = key.create_subkey_with_flags(name, KEY_ALL_ACCESS | view)?;
        import(&sub, child, view)?;
    }
    Ok(())
}

#[derive(Serialize, Deserialize)]
pub enum Entry {
    Moved { from: PathBuf, stored: String },
    Key { key: RegPath, tree: RegTree },
    Value { key: RegPath, name: String, vtype: u32, bytes: Vec<u8> },
    Task { name: String, stored: String },
    /// Inicialização desativada: restaurar reativa.
    TaskDisabled { name: String },
    ServiceDisabled { name: String, start: u32 },
    PathEntry { key: RegPath, name: String, entry: String },
}

#[derive(Serialize, Deserialize)]
pub struct Manifest {
    pub label: String,
    pub entries: Vec<Entry>,
}

/// Uma sessão de quarentena em disco.
pub struct Session {
    pub dir: PathBuf,
    manifest: Manifest,
}

impl Session {
    pub fn new(root: &Path, label: &str) -> Result<Self, String> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos();
        let dir = root.join("quarentena").join(stamp.to_string());
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let session = Session { dir, manifest: Manifest { label: label.into(), entries: Vec::new() } };
        session.save()?;
        Ok(session)
    }

    fn save(&self) -> Result<(), String> {
        let json = serde_json::to_vec_pretty(&self.manifest).map_err(|e| e.to_string())?;
        let tmp = self.dir.join("manifesto.tmp");
        fs::write(&tmp, json).map_err(|e| e.to_string())?;
        fs::rename(tmp, self.dir.join("manifesto.json")).map_err(|e| e.to_string())
    }

    pub fn record(&mut self, entry: Entry) -> Result<(), String> {
        self.manifest.entries.push(entry);
        self.save()
    }

    fn next_slot(&self) -> String {
        format!("item{}", self.manifest.entries.len())
    }
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    if protect::is_reparse(from) {
        return Err(io::Error::other(format!("link dentro da pasta: {}", from.display())));
    }
    if from.is_dir() {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else if fs::copy(from, to)? != fs::metadata(from)?.len() {
        return Err(io::Error::other("cópia incompleta"));
    }
    Ok(())
}

/// Não segue links: `remove_dir_all` remove a junction, não o destino.
fn delete_path(p: &Path) -> io::Result<()> {
    if p.is_dir() { fs::remove_dir_all(p) } else { fs::remove_file(p) }
}

/// Agenda a exclusão do que ficou preso para o próximo boot (só administrador).
fn delete_on_reboot(p: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
    let mut ok = true;
    if p.is_dir() && !protect::is_reparse(p) {
        for entry in fs::read_dir(p).into_iter().flatten().flatten() {
            ok &= delete_on_reboot(&entry.path());
        }
    }
    let name = sys::wide(p);
    ok & unsafe { MoveFileExW(name.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) != 0 }
}

fn delete_or_schedule(p: &Path) -> Result<String, String> {
    match delete_path(p) {
        Ok(()) => Ok("removido".into()),
        Err(e) if delete_on_reboot(p) => Ok(format!("em uso ({e}); será removido no próximo reinício")),
        Err(e) => Err(format!("não removido: {e}")),
    }
}

/// Move para a quarentena. Entre volumes (ou com arquivo preso) copia, confere e só então apaga.
fn quarantine_path(p: &Path, session: &mut Session) -> Result<String, String> {
    let stored = session.next_slot();
    let dest = session.dir.join(&stored);
    session.record(Entry::Moved { from: p.to_path_buf(), stored })?;
    if fs::rename(p, &dest).is_ok() {
        return Ok("em quarentena".into());
    }
    if let Err(e) = copy_tree(p, &dest) {
        let _ = delete_path(&dest);
        return Err(format!("não copiado para a quarentena, mantido: {e}"));
    }
    delete_or_schedule(p).map(|r| format!("copiado para a quarentena; {r}"))
}

fn delete_key(key: &RegPath) -> io::Result<()> {
    let (parent, name) = key.path.rsplit_once('\\').ok_or_else(|| io::Error::other("chave raiz"))?;
    let parent = RegPath::new(key.hive, key.wow32, parent).open(KEY_ALL_ACCESS)?;
    // Apaga os filhos na mesma visão antes da própria chave.
    for sub in key.subkeys() {
        delete_key(&key.child(&sub))?;
    }
    parent.delete_subkey_with_flags(name, key.flags())
}

fn remove_one(target: &Target, others: &[App], session: &mut Option<Session>) -> Result<String, String> {
    let e = |e: io::Error| e.to_string();
    match target {
        Target::Path(p) => {
            protect::check_path(p, others)?;
            if p.symlink_metadata().is_err() {
                return Ok("já não existia".into());
            }
            match session {
                Some(s) => quarantine_path(p, s),
                None => delete_or_schedule(p),
            }
        }
        Target::Key(key) => {
            protect::check_key(key, others)?;
            if !key.exists() {
                return Ok("já não existia".into());
            }
            if let Some(s) = session {
                let tree = export(&key.open(KEY_READ).map_err(e)?, key.flags()).map_err(e)?;
                s.record(Entry::Key { key: key.clone(), tree })?;
            }
            delete_key(key).map_err(e)?;
            Ok("removido".into())
        }
        Target::Value { key, name } => {
            protect::check_value(key, name)?;
            let handle = key.open(KEY_READ | KEY_SET_VALUE).map_err(e)?;
            let Ok(value) = handle.get_raw_value(name) else { return Ok("já não existia".into()) };
            if let Some(s) = session {
                s.record(Entry::Value {
                    key: key.clone(),
                    name: name.clone(),
                    vtype: value.vtype.clone() as u32,
                    bytes: value.bytes.to_vec(),
                })?;
            }
            handle.delete_value(name).map_err(e)?;
            Ok("removido".into())
        }
        Target::PathEntry { key, name, entry } => {
            protect::check_path_entry(key, name, entry)?;
            let handle = key.open(KEY_READ | KEY_SET_VALUE).map_err(e)?;
            // Lê de novo agora: a lista pode ter mudado desde a varredura.
            let value = handle.get_raw_value(name).map_err(e)?;
            let text: String = handle.get_value(name).map_err(e)?;
            let Some(rest) = without_entry(&text, entry) else { return Ok("já não existia".into()) };
            if let Some(s) = session {
                s.record(Entry::PathEntry { key: key.clone(), name: name.clone(), entry: entry.clone() })?;
            }
            set_text(&handle, name, value.vtype, &rest).map_err(e)?;
            Ok("entrada removida".into())
        }
        Target::Service(name) => {
            protect::check_service(name)?;
            if let Some(s) = session {
                let key = protect::service_key(name)?;
                let tree = export(&key.open(KEY_READ).map_err(e)?, key.flags()).map_err(e)?;
                s.record(Entry::Key { key, tree })?;
            }
            let _ = stop_service(name);
            let mut c = system_exe("sc.exe");
            c.args(["delete", name]);
            sys::run(c)?;
            Ok("serviço excluído".into())
        }
        Target::Task(name) => {
            protect::check_task(name)?;
            if let Some(s) = session {
                let stored = s.next_slot();
                let xml = windir().join(r"System32\Tasks").join(name.trim_start_matches('\\'));
                fs::copy(xml, s.dir.join(&stored)).map_err(e)?;
                s.record(Entry::Task { name: name.clone(), stored })?;
            }
            let mut c = system_exe("schtasks.exe");
            c.args(["/Delete", "/F", "/TN", name]);
            sys::run(c)?;
            Ok("tarefa excluída".into())
        }
    }
}

pub fn stop_service(name: &str) -> Result<(), String> {
    protect::check_service(name)?;
    let mut c = system_exe("sc.exe");
    c.args(["stop", name]);
    sys::run(c).map(drop)
}

/// Remove os itens escolhidos. `others` são os demais programas, cujas pastas ficam intocadas.
/// Com ponto de restauração, nada é apagado se ele não for criado.
pub fn remove(
    targets: &[Target],
    others: &[App],
    mode: Backup,
    root: &Path,
    label: &str,
) -> Result<Vec<String>, String> {
    if mode.restore_point() {
        sys::create_restore_point(&format!("TraceWipe {label}"))?;
    }
    let mut session = mode.quarantines().then(|| Session::new(root, label)).transpose()?;
    let log = targets
        .iter()
        .map(|t| match remove_one(t, others, &mut session) {
            Ok(msg) => format!("OK    {t}: {msg}"),
            Err(msg) => format!("FALHA {t}: {msg}"),
        })
        .collect();
    if targets.iter().any(|t| matches!(t, Target::Value { key, .. } | Target::PathEntry { key, .. } if touches_environment(key))) {
        announce_environment();
    }
    Ok(log)
}

/// Desativa uma tarefa ou serviço registrando como estava.
pub fn disable_startup(target: &Target, root: &Path, label: &str) -> Result<String, String> {
    match target {
        Target::Task(name) => {
            protect::check_task(name)?;
            Session::new(root, label)?.record(Entry::TaskDisabled { name: name.clone() })?;
            let mut c = system_exe("schtasks.exe");
            c.args(["/Change", "/DISABLE", "/TN", name]);
            sys::run(c)?;
            Ok("tarefa desativada".into())
        }
        Target::Service(name) => {
            protect::check_service(name)?;
            let start = protect::service_key(name)?
                .open(KEY_READ)
                .and_then(|k| k.get_value::<u32, _>("Start"))
                .map_err(|e| e.to_string())?;
            Session::new(root, label)?.record(Entry::ServiceDisabled { name: name.clone(), start })?;
            let mut c = system_exe("sc.exe");
            c.args(["config", name, "start=", "disabled"]);
            sys::run(c)?;
            let _ = stop_service(name);
            Ok("serviço desativado".into())
        }
        // Valores Run e atalhos de inicialização saem para a quarentena.
        other => {
            let log = remove(std::slice::from_ref(other), &[], Backup::Quarantine, root, label)?.join("\n");
            if log.starts_with("OK") { Ok(log) } else { Err(log) }
        }
    }
}

/// Sessões de quarentena: (id, rótulo, quantidade de itens), da mais nova para a mais antiga.
pub fn list_backups(root: &Path) -> Vec<(String, String, usize)> {
    let mut list: Vec<_> = fs::read_dir(root.join("quarentena"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|d| {
            let m = load(&d.path()).ok()?;
            Some((d.file_name().to_string_lossy().into_owned(), m.label, m.entries.len()))
        })
        .filter(|b| b.2 > 0)
        .collect();
    list.sort_by(|a, b| b.0.cmp(&a.0));
    list
}

/// Sessões de todos os lugares de quarentena: (lugar, id, rótulo, itens), da mais nova para a mais antiga.
pub fn list_all(roots: &[PathBuf]) -> Vec<(PathBuf, String, String, usize)> {
    let mut all: Vec<_> = roots
        .iter()
        .flat_map(|root| list_backups(root).into_iter().map(|(id, label, n)| (root.clone(), id, label, n)))
        .collect();
    all.sort_by(|a, b| b.1.cmp(&a.1));
    all
}

fn load(dir: &Path) -> Result<Manifest, String> {
    let bytes = fs::read(dir.join("manifesto.json")).map_err(|e| e.to_string())?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

fn session_dir(root: &Path, id: &str) -> Result<PathBuf, String> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return Err("identificador de backup inválido".into());
    }
    Ok(root.join("quarentena").join(id))
}

fn restore_entry(entry: &Entry, dir: &Path) -> Result<String, String> {
    let e = |e: io::Error| e.to_string();
    match entry {
        Entry::Moved { from, stored } => {
            let src = dir.join(stored);
            if src.symlink_metadata().is_err() {
                return Ok(format!("{}: nada guardado", from.display()));
            }
            if from.exists() {
                return Err(format!("{}: já existe, não sobrescrito", from.display()));
            }
            if let Some(parent) = from.parent() {
                fs::create_dir_all(parent).map_err(e)?;
            }
            if fs::rename(&src, from).is_err() {
                copy_tree(&src, from).map_err(e)?;
                delete_path(&src).map_err(e)?;
            }
            Ok(from.display().to_string())
        }
        Entry::Key { key, tree } => {
            if key.exists() {
                return Err(format!("{key}: já existe, não sobrescrita"));
            }
            let (handle, _) = key
                .root()
                .create_subkey_with_flags(&key.path, KEY_ALL_ACCESS | key.flags())
                .map_err(e)?;
            import(&handle, tree, key.flags()).map_err(e)?;
            Ok(key.to_string())
        }
        Entry::Value { key, name, vtype, bytes } => {
            let (handle, _) = key
                .root()
                .create_subkey_with_flags(&key.path, KEY_ALL_ACCESS | key.flags())
                .map_err(e)?;
            if handle.get_raw_value(name).is_ok() {
                return Err(format!("{key} [{name}]: já existe, não sobrescrito"));
            }
            set_raw(&handle, name, *vtype, bytes).map_err(e)?;
            Ok(format!("{key} [{name}]"))
        }
        Entry::PathEntry { key, name, entry } => {
            let handle = key.open(KEY_READ | KEY_SET_VALUE).map_err(e)?;
            let vtype = handle.get_raw_value(name).map_or(REG_EXPAND_SZ, |v| v.vtype);
            let text: String = handle.get_value(name).unwrap_or_default();
            if let Some(list) = with_entry(&text, entry) {
                set_text(&handle, name, vtype, &list).map_err(e)?;
            }
            Ok(format!("{key} [{name}] {entry}"))
        }
        Entry::Task { name, stored } => {
            let mut c = system_exe("schtasks.exe");
            c.args(["/Create", "/TN", name, "/XML"]).arg(dir.join(stored));
            sys::run(c)?;
            Ok(format!("tarefa {name}"))
        }
        Entry::TaskDisabled { name } => {
            let mut c = system_exe("schtasks.exe");
            c.args(["/Change", "/ENABLE", "/TN", name]);
            sys::run(c)?;
            Ok(format!("tarefa {name} reativada"))
        }
        Entry::ServiceDisabled { name, start } => {
            let key = protect::service_key(name)?.open(KEY_SET_VALUE).map_err(e)?;
            key.set_value("Start", start).map_err(e)?;
            Ok(format!("serviço {name} reativado (pode exigir reinício)"))
        }
    }
}

pub fn restore(root: &Path, id: &str) -> Result<Vec<String>, String> {
    let dir = session_dir(root, id)?;
    let manifest = load(&dir)?;
    let log = manifest
        .entries
        .iter()
        .rev()
        .map(|entry| match restore_entry(entry, &dir) {
            Ok(m) => format!("Restaurado: {m}"),
            Err(m) => format!("FALHA: {m}"),
        })
        .collect();
    let environment = |e: &Entry| matches!(e, Entry::Value { key, .. } | Entry::PathEntry { key, .. } if touches_environment(key));
    if manifest.entries.iter().any(environment) {
        announce_environment();
    }
    Ok(log)
}

/// Esvazia uma sessão: a partir daqui não há como desfazer.
pub fn purge(root: &Path, id: &str) -> Result<(), String> {
    fs::remove_dir_all(session_dir(root, id)?).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::Hive;

    #[test]
    fn quarantine_round_trip_for_folder_key_and_value() {
        let id = std::process::id();
        // Fora do %TEMP%, que pode vir em nome curto.
        let base = sys::env_path("LOCALAPPDATA").unwrap().join(format!("lt-teste-{id}"));
        let app = base.join("app");
        fs::create_dir_all(app.join("sub")).unwrap();
        fs::write(app.join("sub").join("a.txt"), "conteudo").unwrap();

        let key = RegPath::new(Hive::Hkcu, false, format!(r"SOFTWARE\TraceWipeTeste{id}"));
        let (handle, _) = key.root().create_subkey_with_flags(&key.path, KEY_ALL_ACCESS).unwrap();
        handle.set_value("nome", &"valor").unwrap();
        handle.create_subkey("filho").unwrap().0.set_value("n", &7u32).unwrap();
        drop(handle);

        let run = RegPath::new(Hive::Hkcu, false, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run");
        let value = format!("TraceWipeTeste{id}");
        run.open(KEY_SET_VALUE).unwrap().set_value(&value, &"inofensivo.exe").unwrap();

        let targets = [
            Target::Path(app.clone()),
            Target::Key(key.clone()),
            Target::Value { key: run.clone(), name: value.clone() },
        ];
        let log = remove(&targets, &[], Backup::Quarantine, &base, "teste").unwrap();
        assert!(log.iter().all(|l| l.starts_with("OK")), "{log:?}");
        assert!(!app.exists() && !key.exists() && run.string(&value).is_empty());

        let backups = list_backups(&base);
        let log = restore(&base, &backups[0].0).unwrap();
        assert!(log.iter().all(|l| l.starts_with("Restaurado")), "{log:?}");
        assert_eq!(fs::read_to_string(app.join("sub").join("a.txt")).unwrap(), "conteudo");
        assert_eq!(key.string("nome"), "valor");
        let child: u32 = key.child("filho").open(KEY_READ).unwrap().get_value("n").unwrap();
        assert_eq!(child, 7);
        assert_eq!(run.string(&value), "inofensivo.exe");

        delete_key(&key).unwrap();
        run.open(KEY_SET_VALUE).unwrap().delete_value(&value).unwrap();
        purge(&base, &backups[0].0).unwrap();
        assert!(purge(&base, r"..\..").is_err());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn without_backup_deletes_and_keeps_nothing() {
        assert!(!Backup::None.quarantines() && !Backup::None.restore_point());
        let base = std::env::temp_dir().join(format!("tracewipe-sem-backup-{}", std::process::id()));
        let (folder, data) = (base.join("App"), base.join("dados"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a.txt"), "x").unwrap();
        let log = remove(&[Target::Path(folder.clone())], &[], Backup::None, &data, "teste").unwrap();
        let (gone, kept) = (!folder.exists(), data.exists());
        fs::remove_dir_all(base).unwrap();
        assert!(gone && !kept, "{log:?}");
    }

    #[test]
    fn edits_one_entry_of_a_list_and_restores_it() {
        assert_eq!(without_entry(r"%A%\x;D:\App\;C:\b;", r"d:\app").as_deref(), Some(r"%A%\x;C:\b;"));
        assert_eq!(without_entry(r"D:\AppPro", r"D:\App"), None);
        assert_eq!(with_entry(r"C:\b;", r"D:\App").as_deref(), Some(r"C:\b;D:\App"));
        assert_eq!(with_entry(r"C:\b;d:\app\", r"D:\App"), None);

        // Variável de teste própria: o `PATH` verdadeiro nunca é escrito aqui.
        let name = format!("TRACEWIPE_TESTE_{}", std::process::id());
        let key = protect::environment_keys()[0].clone();
        let handle = key.open(KEY_READ | KEY_SET_VALUE).unwrap();
        set_text(&handle, &name, REG_EXPAND_SZ, r"%SystemRoot%;D:\TraceWipeTeste").unwrap();
        let root = std::env::temp_dir().join(&name);
        let target = Target::PathEntry { key: key.clone(), name: name.clone(), entry: r"D:\TraceWipeTeste".into() };
        let log = remove(std::slice::from_ref(&target), &[], Backup::Quarantine, &root, "teste").unwrap();
        let after = handle.get_raw_value(&name).unwrap();
        let text: String = handle.get_value(&name).unwrap();
        let restored = restore(&root, &list_backups(&root)[0].0).unwrap();
        let back: String = handle.get_value(&name).unwrap();
        handle.delete_value(&name).unwrap();
        fs::remove_dir_all(root).unwrap();

        assert!(log[0].starts_with("OK"), "{log:?} {restored:?}");
        assert!(after.vtype == REG_EXPAND_SZ && text == "%SystemRoot%", "{text}");
        assert_eq!(back, r"%SystemRoot%;D:\TraceWipeTeste");
    }
}
