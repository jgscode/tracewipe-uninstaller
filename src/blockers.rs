//! Descobre o que pode impedir a desinstalação e sugere como resolver.
use crate::protect::{is_within, norm};
use crate::remove::{self, Target};
use crate::sys::{self, windir};
use std::path::{Path, PathBuf};
use sysinfo::{Pid, ProcessesToUpdate, System};
use windows_sys::Win32::System::RestartManager::*;

#[derive(Clone, Debug)]
pub enum Action {
    /// (pid, início do processo), para não matar outro que reaproveitou o PID.
    Process { pid: u32, started: u64 },
    Startup(Target),
    /// Sem ação automática: só reiniciar ajuda.
    None,
}

#[derive(Clone, Debug)]
pub struct Blocker {
    pub description: String,
    pub suggestion: String,
    pub action: Action,
}

const CRITICAL: [&str; 10] =
    ["system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "svchost.exe", "dwm.exe"];

/// Arquivos executáveis da pasta, para perguntar ao Restart Manager quem os usa.
fn binaries(dir: &Path, out: &mut Vec<PathBuf>) {
    for path in crate::scan::children(dir) {
        if out.len() >= 500 || crate::protect::is_reparse(&path) {
            continue;
        }
        if path.is_dir() {
            binaries(&path, out);
        } else if path.extension().is_some_and(|e| ["exe", "dll", "sys", "ocx"].iter().any(|x| e.eq_ignore_ascii_case(x))) {
            out.push(path);
        }
    }
}

/// PIDs que seguram algum dos arquivos, segundo o Restart Manager.
fn holders(files: &[PathBuf]) -> Vec<u32> {
    if files.is_empty() {
        return Vec::new();
    }
    let mut session = 0;
    let mut key = [0u16; 33]; // CCH_RM_SESSION_KEY + 1
    let names: Vec<Vec<u16>> = files.iter().map(sys::wide).collect();
    let pointers: Vec<*const u16> = names.iter().map(|n| n.as_ptr()).collect();
    unsafe {
        if RmStartSession(&mut session, 0, key.as_mut_ptr()) != 0 {
            return Vec::new();
        }
        let mut pids = Vec::new();
        let null = std::ptr::null::<u8>();
        if RmRegisterResources(session, pointers.len() as u32, pointers.as_ptr(), 0, null.cast(), 0, null.cast()) == 0 {
            let (mut needed, mut count, mut reasons) = (0, 64, 0);
            let mut info = vec![RM_PROCESS_INFO::default(); 64];
            if RmGetList(session, &mut needed, &mut count, info.as_mut_ptr(), &mut reasons) == 0 {
                pids = info.iter().take(count as usize).map(|i| i.Process.dwProcessId).collect();
            }
        }
        RmEndSession(session);
        pids
    }
}

fn is_critical(name: &str, exe: Option<&Path>) -> bool {
    CRITICAL.contains(&name.to_lowercase().as_str()) || exe.is_some_and(|e| is_within(e, &windir()))
}

/// `dir` deve ser a pasta validada por `scan::location`.
pub fn find(dir: &Path) -> Result<Vec<Blocker>, String> {
    let mut system = System::new().map_err(|e| e.to_string())?;
    system.refresh_processes(ProcessesToUpdate::All, true);
    let mut files = Vec::new();
    binaries(dir, &mut files);
    let locking = holders(&files);
    let own = std::process::id();

    let mut list: Vec<Blocker> = system
        .processes()
        .iter()
        .filter(|(pid, p)| {
            // Threads aparecem como processos em algumas plataformas; no Windows não.
            let inside = p.exe().is_some_and(|e| is_within(e, dir));
            pid.as_u32() != own && (inside || locking.contains(&pid.as_u32()))
        })
        .map(|(pid, p)| {
            let name = p.name().to_string_lossy().into_owned();
            let description = format!("Processo {name} (PID {}) usa arquivos do programa", pid.as_u32());
            if is_critical(&name, p.exe()) {
                Blocker {
                    description,
                    suggestion: "É um processo do Windows e não será encerrado. Reinicie e tente de novo.".into(),
                    action: Action::None,
                }
            } else {
                Blocker {
                    description,
                    suggestion: "Feche o programa (salve seu trabalho) ou encerre o processo.".into(),
                    action: Action::Process { pid: pid.as_u32(), started: p.start_time() },
                }
            }
        })
        .collect();

    for target in crate::scan::autostart(dir) {
        let suggestion = match &target {
            Target::Service(_) => "Parar e desativar o serviço, depois tentar de novo.",
            _ => "Remover da inicialização, reiniciar o computador e tentar de novo.",
        };
        list.push(Blocker {
            description: format!("Inicia com o sistema: {target}"),
            suggestion: suggestion.into(),
            action: Action::Startup(target),
        });
    }
    list.sort_by_key(|b| norm(Path::new(&b.description)));
    Ok(list)
}

/// Aplica a solução. `force` encerra sem deixar o programa salvar.
pub fn resolve(action: &Action, force: bool, root: &Path) -> Result<String, String> {
    match action {
        Action::None => Err("não há ação automática; reinicie o computador".into()),
        Action::Startup(target) => remove::disable_startup(target, root, "inicialização desativada"),
        Action::Process { pid, started } => {
            let mut system = System::new().map_err(|e| e.to_string())?;
            system.refresh_processes(ProcessesToUpdate::All, true);
            let Some(process) = system.process(Pid::from_u32(*pid)) else { return Ok("o processo já saiu".into()) };
            let name = process.name().to_string_lossy().into_owned();
            if process.start_time() != *started || is_critical(&name, process.exe()) {
                return Err("o processo mudou desde a verificação; verifique de novo".into());
            }
            let mut c = sys::system_exe("taskkill.exe");
            c.args(["/PID", &pid.to_string()]);
            if force {
                c.arg("/F");
            }
            sys::run(c)?;
            Ok(if force { "processo encerrado".into() } else { "pedido de fechamento enviado".into() })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_and_closes_process_holding_a_file() {
        let dir = sys::env_path("LOCALAPPDATA").unwrap().join(format!("lt-bloqueio-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Cópia do ping: um processo inofensivo rodando de dentro da pasta do "programa".
        let exe = dir.join("falso.exe");
        std::fs::copy(windir().join(r"System32\PING.EXE"), &exe).unwrap();
        let mut child = std::process::Command::new(&exe)
            .args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));

        let found = find(&dir).unwrap();
        let by_rm = holders(std::slice::from_ref(&exe));
        let action = found.iter().map(|b| &b.action).find(|a| matches!(a, Action::Process { pid, .. } if *pid == child.id()));
        let result = action.map(|a| resolve(a, true, &dir));
        let _ = child.kill();
        child.wait().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::fs::remove_dir_all(&dir).unwrap();

        assert!(matches!(result, Some(Ok(_))), "{found:?}");
        assert!(by_rm.contains(&child.id()), "Restart Manager: {by_rm:?}");
    }
}
