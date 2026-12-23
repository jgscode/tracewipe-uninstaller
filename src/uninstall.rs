//! Executa o desinstalador oficial e interpreta o resultado.
use crate::inventory::{App, Source};
use crate::scan::{self, Residue};
use crate::sys::{self, windir};
use std::collections::HashSet;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessesToUpdate, System};

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Removed,
    RebootRequired,
    Cancelled,
    Busy,
    AlreadyGone,
    /// Sem desinstalador utilizável.
    Broken(String),
    Failed(String),
    StillInstalled,
}

impl Outcome {
    /// Só faz sentido procurar resíduos quando o programa de fato saiu.
    pub fn allows_scan(&self) -> bool {
        matches!(self, Outcome::Removed | Outcome::RebootRequired | Outcome::AlreadyGone)
    }

    pub fn advice(&self) -> String {
        match self {
            Outcome::Removed => "Desinstalado. Revise os resíduos.".into(),
            Outcome::RebootRequired => "Desinstalado; reinicie para concluir.".into(),
            Outcome::Cancelled => "Desinstalação cancelada. Nada foi varrido.".into(),
            Outcome::Busy => "Outra instalação está em andamento. Aguarde-a terminar e tente de novo.".into(),
            Outcome::AlreadyGone => "O programa já não estava instalado. Revise os resíduos.".into(),
            Outcome::Broken(e) => format!("Desinstalador ausente ou quebrado ({e}). Use a remoção forçada."),
            Outcome::Failed(e) => format!("O desinstalador falhou ({e}). Verifique os bloqueios."),
            Outcome::StillInstalled => "O programa continua registrado. Verifique os bloqueios ou use a remoção forçada.".into(),
        }
    }
}

/// Separa executável e argumentos, inclusive em caminhos com espaço e sem aspas.
pub fn split_command(command: &str) -> Option<(String, String)> {
    let command = command.trim();
    if command.is_empty() {
        return None;
    }
    if let Some(rest) = command.strip_prefix('"') {
        let (exe, args) = rest.split_once('"')?;
        return Some((exe.into(), args.trim().into()));
    }
    let lower = command.to_ascii_lowercase();
    let end = lower
        .match_indices(".exe")
        .map(|(i, _)| i + 4)
        .find(|&i| lower[i..].starts_with(' ') || i == lower.len())
        .unwrap_or_else(|| command.find(' ').unwrap_or(command.len()));
    Some((command[..end].into(), command[end..].trim().into()))
}

fn product_code(app: &App) -> Option<&str> {
    let name = app.key.as_ref()?.path.rsplit('\\').next()?;
    let guid = name.len() == 38
        && name.starts_with('{')
        && name.ends_with('}')
        && name[1..37].chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    guid.then_some(name)
}

const UNRELATED: [&str; 6] = ["msedge.exe", "chrome.exe", "firefox.exe", "brave.exe", "opera.exe", "explorer.exe"];

/// Espera o processo e todos os descendentes: muitos desinstaladores se copiam e relançam.
pub(crate) fn wait_tree(mut cmd: Command) -> Result<i32, std::io::Error> {
    // O desinstalador não pode escrever no stdout nem ler o stdin: no MCP, são o canal JSON-RPC.
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let mut family: HashSet<Pid> = HashSet::from([Pid::from_u32(child.id())]);
    let mut system = System::new().map_err(std::io::Error::other)?;
    let limit = Instant::now() + Duration::from_secs(30 * 60);
    let mut code = None;
    loop {
        system.refresh_processes(ProcessesToUpdate::All, true);
        for (pid, process) in system.processes() {
            let name = process.name().to_string_lossy().to_lowercase();
            if process.parent().is_some_and(|p| family.contains(&p)) && !UNRELATED.contains(&name.as_str()) {
                family.insert(*pid);
            }
        }
        if code.is_none() {
            code = child.try_wait()?.map(|s| s.code().unwrap_or(-1));
        }
        let own = Pid::from_u32(child.id());
        let descendants = family.iter().any(|p| *p != own && system.process(*p).is_some());
        match code {
            Some(c) if !descendants => return Ok(c),
            _ if Instant::now() > limit => return Err(std::io::Error::other("tempo esgotado (30 min)")),
            _ => std::thread::sleep(Duration::from_millis(500)),
        }
    }
}

fn outcome(code: i32, msi: bool) -> Outcome {
    match code {
        0 => Outcome::Removed,
        3010 | 1641 => Outcome::RebootRequired,
        1602 => Outcome::Cancelled,
        1618 if msi => Outcome::Busy,
        1605 | 1614 if msi => Outcome::AlreadyGone,
        other => Outcome::Failed(format!("código {other}")),
    }
}

fn uninstall_store(app: &App) -> Outcome {
    let valid = app.package.chars().all(|c| c.is_ascii_alphanumeric() || "._-~".contains(c));
    if !valid || app.package.is_empty() {
        return Outcome::Failed("nome de pacote inválido".into());
    }
    match sys::powershell(&format!("Remove-AppxPackage -Package '{}'", app.package)) {
        Ok(_) => Outcome::Removed,
        Err(e) => Outcome::Failed(e),
    }
}

/// Executa o desinstalador oficial. Irreversível.
pub fn uninstall(app: &App) -> Outcome {
    if let Err(e) = app.ensure_removable() {
        return Outcome::Failed(e);
    }
    if app.source == Source::Store {
        return uninstall_store(app);
    }
    let code = product_code(app).filter(|_| app.source == Source::Msi);
    let cmd = if let Some(code) = code {
        let mut c = Command::new(windir().join(r"System32\msiexec.exe"));
        c.arg(format!("/X{code}"));
        c
    } else {
        let Some((exe, args)) = split_command(&app.uninstall_command) else {
            return Outcome::Broken("sem comando registrado".into());
        };
        if Path::new(&exe).is_absolute() && !Path::new(&exe).exists() {
            return Outcome::Broken(format!("{exe} não existe"));
        }
        let mut c = Command::new(exe);
        c.raw_arg(args);
        c
    };
    let msi = app.source == Source::Msi;
    let result = match wait_tree(cmd) {
        Ok(c) => outcome(c, msi),
        Err(e) if e.raw_os_error() == Some(740) => Outcome::Failed("exige administrador".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Outcome::Broken(e.to_string()),
        Err(e) => Outcome::Failed(e.to_string()),
    };
    // Alguns desinstaladores removem o programa e mesmo assim saem com erro.
    if matches!(result, Outcome::Failed(_)) && app.key.is_some() && !app.still_installed() {
        return Outcome::Removed;
    }
    if result == Outcome::Removed {
        // A chave some alguns instantes depois de o desinstalador fechar.
        for _ in 0..10 {
            if !app.still_installed() {
                return result;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        return Outcome::StillInstalled;
    }
    result
}

/// Desinstala e, se o programa saiu, procura o que sobrou.
pub fn uninstall_and_scan(app: &App, others: &[App]) -> (Outcome, Option<Vec<Residue>>) {
    let known = scan::location(app, others);
    let outcome = uninstall(app);
    let items = outcome.allows_scan().then(|| scan::scan_at(app, others, known));
    (outcome, items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_uninstall_commands() {
        let split = |s| split_command(s).unwrap();
        assert_eq!(split(r#""C:\a b\u.exe" /S"#), (r"C:\a b\u.exe".into(), "/S".into()));
        assert_eq!(split(r"C:\Program Files\x\un.exe /x y"), (r"C:\Program Files\x\un.exe".into(), "/x y".into()));
        assert_eq!(split("MsiExec.exe /I{ABC}"), ("MsiExec.exe".into(), "/I{ABC}".into()));
        assert!(split_command("  ").is_none());
    }

    /// Fluxo completo com um app falso cujo desinstalador é um .cmd que sai com código 1.
    fn run_fake(removes_key: bool) -> (Outcome, Option<Vec<Residue>>, std::path::PathBuf) {
        use crate::inventory::{Hive, RegPath, UNINSTALL};
        let name = format!("LtSair{}{}", u8::from(removes_key), std::process::id());
        let dir = sys::env_path("LOCALAPPDATA").unwrap().join("Programs").join(&name);
        std::fs::create_dir_all(&dir).unwrap();
        let key = RegPath::new(Hive::Hkcu, false, format!(r"{UNINSTALL}\{name}"));
        key.root().create_subkey(&key.path).unwrap().0.set_value("DisplayName", &name).unwrap();
        let delete = if removes_key { format!("reg delete \"HKCU\\{}\" /f", key.path) } else { String::new() };
        let script = dir.with_extension("cmd");
        std::fs::write(&script, format!("@echo off\r\necho ruido\r\n{delete}\r\nexit /b 1\r\n")).unwrap();

        let app = App {
            id: name.clone(),
            name,
            publisher: String::new(),
            version: String::new(),
            source: Source::Win32,
            location: Some(dir.clone()),
            uninstall_command: format!(r#""{}" /c "{}""#, windir().join(r"System32\cmd.exe").display(), script.display()),
            key: Some(key.clone()),
            package: String::new(),
            family: String::new(),
            ..App::default()
        };
        let (outcome, items) = uninstall_and_scan(&app, &[]);
        let _ = key.root().delete_subkey_all(&key.path);
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_file(script).unwrap();
        (outcome, items, dir)
    }

    #[test]
    fn error_exit_after_removing_still_scans_leftovers() {
        let (outcome, items, dir) = run_fake(true);
        assert_eq!(outcome, Outcome::Removed);
        let items = items.unwrap();
        assert!(items.iter().any(|r| r.target == crate::remove::Target::Path(dir.clone())), "{items:?}");
    }

    #[test]
    fn error_exit_keeping_the_app_skips_scan() {
        let (outcome, items, _) = run_fake(false);
        assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
        assert!(items.is_none());
    }

    #[test]
    fn maps_exit_codes() {
        assert_eq!(outcome(1602, true), Outcome::Cancelled);
        assert!(!outcome(1602, true).allows_scan());
        assert!(outcome(3010, false).allows_scan());
        assert!(!outcome(1, false).allows_scan());
    }
}
