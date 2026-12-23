//! Chamadas ao sistema: comandos, PowerShell, pastas, ponto de restauração e reinício.
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Nome anterior do app: a pasta de dados dele ainda pode guardar backups.
pub const LEGACY_NAME: &str = "LimpaTotal";
const RESUME_TASK: &str = "TraceWipeRetomar";

pub fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn windir() -> PathBuf {
    env_path("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())
}

/// Executável do System32 por caminho completo, para um processo elevado não cair em PATH alheio.
pub fn system_exe(name: &str) -> Command {
    let mut c = Command::new(windir().join("System32").join(name));
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

pub fn run(mut cmd: Command) -> Result<String, String> {
    let out = cmd.output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        return Ok(stdout);
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let msg = if err.trim().is_empty() { stdout.trim() } else { err.trim() };
    Err(format!("código {}: {msg}", out.status.code().unwrap_or(-1)))
}

pub fn powershell(script: &str) -> Result<String, String> {
    let mut c = system_exe(r"WindowsPowerShell\v1.0\powershell.exe");
    let script = format!(
        "$ErrorActionPreference='Stop';[Console]::OutputEncoding=[Text.Encoding]::UTF8;{script}"
    );
    c.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    run(c)
}

pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}

pub fn is_admin() -> bool {
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

/// Elevado: dentro de Program Files, onde usuários comuns não conseguem plantar um manifesto
/// que seria restaurado com privilégios. Sem elevação: no perfil do próprio usuário.
pub fn data_dir() -> Result<PathBuf, String> {
    let var = if is_admin() { "ProgramFiles" } else { "LOCALAPPDATA" };
    let base = env_path(var).ok_or_else(|| format!("variável {var} ausente"))?;
    let dir = base.join("TraceWipe").join("dados");
    let migrated = migrate(&base, &dir)?;
    if migrated || !dir.exists() {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        if is_admin() {
            restrict(&dir)?;
        }
    }
    Ok(dir)
}

/// Deixa a pasta acessível só a administradores e ao sistema.
pub fn restrict(dir: &Path) -> Result<(), String> {
    let mut c = system_exe("icacls.exe");
    c.arg(dir).args(["/inheritance:r", "/grant:r", "*S-1-5-32-544:(OI)(CI)F", "*S-1-5-18:(OI)(CI)F"]);
    run(c).map(drop)
}

pub fn give_to_admins(dir: &Path) -> Result<(), String> {
    let mut c = system_exe("icacls.exe");
    c.arg(dir).args(["/setowner", "*S-1-5-32-544"]);
    run(c).map(drop)
}

/// Um programa sem elevação não consegue criar nada com este dono.
pub fn owned_by_admins(path: &Path) -> bool {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{
        IsWellKnownSid, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, WinBuiltinAdministratorsSid,
        WinLocalSystemSid,
    };
    let name = wide(path);
    let mut owner: PSID = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let null = std::ptr::null_mut();
    unsafe {
        let status = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            null,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        );
        let ours = status == 0
            && (IsWellKnownSid(owner, WinBuiltinAdministratorsSid) != 0 || IsWellKnownSid(owner, WinLocalSystemSid) != 0);
        if !descriptor.is_null() {
            LocalFree(descriptor);
        }
        ours
    }
}

/// Só discos fixos com NTFS seguram as permissões dos backups.
pub fn is_fixed_ntfs(path: &Path) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumeInformationW};
    const FIXED: u32 = 3;
    let Some(std::path::Component::Prefix(prefix)) = path.components().next() else { return false };
    let mut root = prefix.as_os_str().to_os_string();
    root.push("\\");
    let root = wide(root);
    let mut name = [0u16; 32];
    let null = std::ptr::null_mut();
    unsafe {
        GetDriveTypeW(root.as_ptr()) == FIXED
            && GetVolumeInformationW(root.as_ptr(), std::ptr::null_mut(), 0, null, null, null, name.as_mut_ptr(), 32) != 0
            && String::from_utf16_lossy(&name).starts_with("NTFS")
    }
}

const STARTUP_TASK: &str = "TraceWipeIniciar";

/// Estado real da tarefa que abre o app no logon.
pub fn starts_with_windows() -> bool {
    let mut c = system_exe("schtasks.exe");
    c.args(["/Query", "/TN", STARTUP_TASK]);
    run(c).is_ok()
}

/// Um app que pede elevação não abre pela chave `Run`: usa uma tarefa com privilégio alto. O
/// executável precisa estar em Arquivos de Programas, senão outro programa o trocaria e ganharia
/// privilégio no próximo logon.
pub fn set_start_with_windows(enabled: bool) -> Result<(), String> {
    if !is_admin() {
        return Err("iniciar com o Windows exige administrador".into());
    }
    if !enabled {
        let mut c = system_exe("schtasks.exe");
        c.args(["/Delete", "/F", "/TN", STARTUP_TASK]);
        return run(c).map(drop);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    if !env_path("ProgramFiles").is_some_and(|pf| crate::protect::is_within(&exe, &pf)) {
        return Err("instale o TraceWipe para poder iniciá-lo com o Windows".into());
    }
    let exe = exe.display().to_string().replace('\'', "''");
    // Sem isso a tarefa não roda na bateria e é encerrada depois de 72 horas.
    powershell(&format!(
        "$u=[Security.Principal.WindowsIdentity]::GetCurrent().Name;\
         $t=New-ScheduledTaskTrigger -AtLogOn -User $u;$t.Delay='PT10S';\
         Register-ScheduledTask -Force -TaskName '{STARTUP_TASK}' \
         -Action (New-ScheduledTaskAction -Execute '{exe}') \
         -Trigger $t \
         -Principal (New-ScheduledTaskPrincipal -UserId $u -LogonType Interactive -RunLevel Highest) \
         -Settings (New-ScheduledTaskSettingsSet -ExecutionTimeLimit 0 -AllowStartIfOnBatteries \
         -DontStopIfGoingOnBatteries)|Out-Null"
    ))
    .map(drop)
}

/// Traz os dados gravados com o nome antigo. Se não der para mover, é erro: abrir uma pasta vazia
/// faria os backups parecerem perdidos.
fn migrate(base: &Path, dir: &Path) -> Result<bool, String> {
    let old = base.join(LEGACY_NAME).join("dados");
    if dir.exists() || !old.is_dir() {
        return Ok(false);
    }
    let parent = dir.parent().ok_or("pasta de dados sem pai")?;
    std::fs::create_dir_all(parent).and_then(|()| std::fs::rename(&old, dir)).map_err(|e| {
        format!("os dados em {} não puderam ser movidos para {}: {e}", old.display(), dir.display())
    })?;
    // Só sai se tiver ficado vazia.
    let _ = std::fs::remove_dir(base.join(LEGACY_NAME));
    Ok(true)
}

/// Cria um ponto de restauração e confirma que ele existe. O Windows pode ignorar o pedido
/// sem erro (há um limite de um por 24 h), por isso o número de sequência é comparado.
pub fn create_restore_point(description: &str) -> Result<(), String> {
    if !is_admin() {
        return Err("criar ponto de restauração exige administrador".into());
    }
    let description: String = description
        .chars()
        .filter(|c| c.is_alphanumeric() || " -_.".contains(*c))
        .take(80)
        .collect();
    let last = "[int](Get-ComputerRestorePoint | Measure-Object SequenceNumber -Maximum).Maximum";
    powershell(&format!(
        "$a={last};Checkpoint-Computer -Description '{description}' -RestorePointType APPLICATION_UNINSTALL;\
         $b={last};if($b -le $a){{throw 'o Windows não criou o ponto (limite de 24 h ou Proteção do Sistema desativada)'}}"
    ))
    .map(drop)
    .map_err(|e| format!("Ponto de restauração não criado, nada foi removido: {e}"))
}

/// Agenda a reabertura elevada no próximo logon e reinicia em 30 s.
pub fn reboot_and_resume(app_id: &str) -> Result<(), String> {
    if !is_admin() {
        return Err("reiniciar e retomar exige administrador".into());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::fs::write(data_dir()?.join("retomar.txt"), app_id).map_err(|e| e.to_string())?;
    let mut task = system_exe("schtasks.exe");
    task.args(["/Create", "/F", "/SC", "ONLOGON", "/RL", "HIGHEST", "/TN", RESUME_TASK, "/TR"])
        .arg(format!("\"{}\" --retomar", exe.display()));
    run(task)?;
    let mut shutdown = system_exe("shutdown.exe");
    shutdown.args(["/r", "/t", "30", "/c", "TraceWipe: reiniciando para concluir a desinstalação"]);
    run(shutdown).map(drop)
}

/// Consome a pendência gravada antes do reinício.
pub fn take_pending() -> Option<String> {
    let file = data_dir().ok()?.join("retomar.txt");
    let id = std::fs::read_to_string(&file).ok()?;
    let _ = std::fs::remove_file(file);
    let mut task = system_exe("schtasks.exe");
    task.args(["/Delete", "/F", "/TN", RESUME_TASK]);
    let _ = run(task);
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_data_saved_under_the_old_name_once() {
        let base = std::env::temp_dir().join(format!("tracewipe-migra-{}", std::process::id()));
        let (old, new) = (base.join(LEGACY_NAME).join("dados"), base.join("TraceWipe").join("dados"));
        assert_eq!(migrate(&base, &new), Ok(false));
        std::fs::create_dir_all(old.join("quarentena")).unwrap();
        std::fs::write(old.join("quarentena").join("item"), "x").unwrap();
        assert_eq!(migrate(&base, &new), Ok(true));
        assert!(new.join("quarentena").join("item").is_file() && !base.join(LEGACY_NAME).exists());
        // Com a pasta nova já existindo, nada é sobrescrito.
        std::fs::create_dir_all(&old).unwrap();
        assert_eq!(migrate(&base, &new), Ok(false));
        std::fs::remove_dir_all(base).unwrap();
    }
}
