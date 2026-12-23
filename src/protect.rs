//! Barreira única entre uma sugestão de resíduo e a exclusão. `remove` sempre passa por aqui.
use crate::inventory::{App, Hive, RegPath, UNINSTALL};
use crate::sys::{self, env_path, windir};
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::RwLock;

const REPARSE_POINT: u32 = 0x400;

/// Forma comparável de um caminho: minúsculas e sem barra final.
pub fn norm(p: &Path) -> String {
    p.to_string_lossy().replace('/', r"\").trim_end_matches('\\').to_lowercase()
}

pub fn is_within(child: &Path, parent: &Path) -> bool {
    let (c, p) = (norm(child), norm(parent));
    !p.is_empty() && (c == p || c.starts_with(&format!(r"{p}\")))
}

pub fn is_reparse(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.file_attributes() & REPARSE_POINT != 0)
}

/// Pastas que nunca podem ser removidas (nem um ancestral delas).
fn protected_roots() -> Vec<PathBuf> {
    let mut roots = vec![windir()];
    let mut add = |var: &str, subs: &[&str]| {
        if let Some(base) = env_path(var) {
            roots.push(base.clone());
            roots.extend(subs.iter().map(|s| base.join(s)));
        }
    };
    const PF: &[&str] = &["Common Files", "Common Files\\Microsoft Shared", "Microsoft", "WindowsApps", "Windows NT", "TraceWipe", "LimpaTotal"];
    add("ProgramFiles", PF);
    add("ProgramFiles(x86)", PF);
    add("ProgramW6432", PF);
    const MENU: &[&str] = &[
        "Microsoft",
        "Microsoft\\Windows",
        "Microsoft\\Windows\\Start Menu",
        "Microsoft\\Windows\\Start Menu\\Programs",
        "Microsoft\\Windows\\Start Menu\\Programs\\Startup",
    ];
    add("ProgramData", MENU);
    add("APPDATA", MENU);
    add("LOCALAPPDATA", &["Microsoft", "Microsoft\\Windows", "Packages", "Programs", "Temp", "TraceWipe", "LimpaTotal"]);
    add("PUBLIC", &["Desktop", "Documents"]);
    add(
        "USERPROFILE",
        &["AppData", "AppData\\LocalLow", "AppData\\LocalLow\\Microsoft", "Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos", "OneDrive"],
    );
    roots
}

/// Instaladores para todos os usuários criam atalhos na área de trabalho pública.
fn is_public_shortcut(path: &Path) -> bool {
    let shortcut = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"));
    shortcut && env_path("PUBLIC").is_some_and(|p| path.parent().is_some_and(|d| norm(d) == norm(&p.join("Desktop"))))
}

/// Pastas de quarentena escolhidas pela pessoa: nem elas, nem o que há nelas, nem as que as contêm saem.
static KEPT: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

pub fn keep(folders: Vec<PathBuf>) {
    if let Ok(mut kept) = KEPT.write() {
        *kept = folders;
    }
}

/// Recusa caminhos genéricos, do sistema, através de junctions ou usados por outro programa.
pub fn check_path(path: &Path, others: &[App]) -> Result<(), String> {
    let deny = |why: &str| Err(format!("{}: {why}", path.display()));
    let normal = path.components().filter(|c| matches!(c, Component::Normal(_))).count();
    let dotted = path.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir));
    let on_disk = norm(path).as_bytes().get(1) == Some(&b':');
    if !path.is_absolute() || !on_disk || dotted || normal < 2 {
        return deny("caminho raso, relativo ou de rede");
    }
    // Nomes curtos (PROGRA~1) escapariam da comparação textual.
    if norm(path).contains('~') {
        return deny("nome curto do DOS");
    }
    if is_within(path, &windir()) {
        return deny("dentro da pasta do Windows");
    }
    if KEPT.read().is_ok_and(|kept| kept.iter().any(|k| is_within(path, k) || is_within(k, path))) {
        return deny("guarda a quarentena do TraceWipe");
    }
    for root in protected_roots() {
        if is_within(&root, path) {
            return deny("pasta protegida do sistema ou do perfil");
        }
    }
    // A pasta com o nome antigo continua protegida: pode guardar backups ainda não movidos.
    let ours = |base: &Path| ["TraceWipe", sys::LEGACY_NAME].iter().any(|n| is_within(path, &base.join(n)));
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(pf) = env_path(var)
            && (is_within(path, &pf.join("WindowsApps")) || ours(&pf))
        {
            return deny("área protegida");
        }
    }
    if env_path("LOCALAPPDATA").is_some_and(|l| ours(&l))
        || std::env::current_exe().is_ok_and(|exe| is_within(&exe, path))
    {
        return deny("pertence ao próprio TraceWipe");
    }
    if let Some(profile) = env_path("USERPROFILE")
        && let Some(users) = profile.parent()
        && is_within(path, users)
        && !is_within(path, &profile)
        && !is_public_shortcut(path)
    {
        return deny("perfil de outro usuário ou compartilhado");
    }
    if path.ancestors().any(is_reparse) {
        return deny("junction ou link simbólico no caminho");
    }
    for app in others {
        let Some(loc) = &app.location else { continue };
        // Um local genérico declarado por outro app (ex.: Program Files) não bloqueia tudo.
        let generic = protected_roots().iter().any(|r| is_within(r, loc));
        if !generic && (is_within(loc, path) || is_within(path, loc)) {
            return deny(&format!("usado por outro programa: {}", app.name));
        }
    }
    Ok(())
}

/// Classes compartilhadas por todos os programas: só um verbo (`shell\x`) pode sair.
pub const SHARED_CLASSES: [&str; 6] = ["*", "directory", r"directory\background", "drive", "folder", "allfilesystemobjects"];

/// ProgID ou protocolo que pertence a um programa: não é extensão, estrutura nem coisa do Windows.
pub fn own_class(name: &str) -> bool {
    const STRUCTURAL: [&str; 21] = [
        "*", "directory", "drive", "folder", "allfilesystemobjects", "systemfileassociations", "applications", "clsid",
        "interface", "typelib", "appid", "unknown", "http", "https", "ftp", "mailto", "local settings", "wow6432node",
        "mime", "shell", "extensions",
    ];
    let name = name.to_lowercase();
    !STRUCTURAL.contains(&name.as_str())
        && !["ms-", "microsoft.", "windows."].iter().any(|p| name.starts_with(p))
        && !name.starts_with('.')
        // `txtfile`, `exefile`, `htmlfile`…: tipos do sistema que programas só redirecionam.
        && !name.ends_with("file")
}

/// Os únicos formatos de `Software\Classes` que podem sair; `rest` vem em minúsculas.
fn class_shape(rest: &str) -> bool {
    match rest.split('\\').collect::<Vec<_>>().as_slice() {
        [name] => own_class(name),
        ["applications", _] => true,
        ["clsid", id] => id.starts_with('{'),
        ["systemfileassociations", _, "shell", _] | ["directory", "background", "shell", _] => true,
        [class, "shell", _] => SHARED_CLASSES.contains(class),
        _ => false,
    }
}

/// Arquivos que a chave executa (comandos do `shell`) ou carrega (servidores COM).
pub fn class_programs(key: &RegPath) -> Vec<PathBuf> {
    let command = |k: RegPath| crate::uninstall::split_command(&k.string("")).map(|(exe, _)| PathBuf::from(exe));
    let parts: Vec<&str> = key.path.split('\\').collect();
    if parts.len() > 2 && parts[parts.len() - 2].eq_ignore_ascii_case("shell") {
        return command(key.child("command")).into_iter().collect();
    }
    let shell = key.child("shell");
    let mut found: Vec<PathBuf> =
        shell.subkeys().iter().filter_map(|verb| command(shell.child(verb).child("command"))).collect();
    found.extend(command(key.child("LocalServer32")));
    let library = key.child("InprocServer32").string("");
    if !library.is_empty() {
        found.push(PathBuf::from(library.trim_matches('"')));
    }
    found
}

/// Uma chave de classe só sai se tudo o que ela executa estiver fora do Windows e dos outros programas.
fn check_class(key: &RegPath, rest: &str, others: &[App]) -> Result<(), String> {
    let deny = || Err(format!("{key}: classe protegida ou compartilhada"));
    let programs = class_programs(key);
    let foreign = |p: &PathBuf| {
        !p.is_absolute()
            || is_within(p, &windir())
            || others.iter().filter_map(|a| a.location.as_ref()).any(|loc| {
                !protected_roots().iter().any(|r| is_within(r, loc)) && is_within(p, loc)
            })
    };
    if !class_shape(rest) || programs.is_empty() || programs.iter().any(foreign) {
        return deny();
    }
    Ok(())
}

/// Só permite chaves próprias de um programa; nada estrutural do Windows.
pub fn check_key(key: &RegPath, others: &[App]) -> Result<(), String> {
    let deny = || Err(format!("{key}: chave protegida"));
    let lower = key.path.to_lowercase();
    let parts: Vec<&str> = lower.split('\\').collect();
    if parts.iter().any(|p| p.is_empty()) || parts.first() != Some(&"software") || parts.len() < 2 {
        return deny();
    }
    let uninstall = format!(r"{}\", UNINSTALL.to_lowercase());
    let app_paths = r"software\microsoft\windows\currentversion\app paths\";
    for allowed in [uninstall.as_str(), app_paths] {
        if let Some(rest) = lower.strip_prefix(allowed) {
            return if rest.contains('\\') { deny() } else { Ok(()) };
        }
    }
    if let Some(rest) = lower.strip_prefix(r"software\classes\") {
        return check_class(key, rest, others);
    }
    const SHARED: [&str; 7] = ["microsoft", "classes", "policies", "wow6432node", "windows", "clients", "registeredapplications"];
    if SHARED.contains(&parts[1]) {
        return deny();
    }
    Ok(())
}

/// Onde o Windows guarda as variáveis de ambiente do usuário e da máquina.
pub fn environment_keys() -> [RegPath; 2] {
    [
        RegPath::new(Hive::Hkcu, false, "Environment"),
        RegPath::new(Hive::Hklm, false, r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"),
    ]
}

/// Variáveis que o Windows usa: nunca saem inteiras, mesmo que apontem para um programa.
fn system_variable(name: &str) -> bool {
    const NAMES: [&str; 18] = [
        "path", "pathext", "comspec", "temp", "tmp", "psmodulepath", "windir", "systemroot", "systemdrive", "os",
        "programdata", "appdata", "localappdata", "userprofile", "homepath", "public", "allusersprofile", "driverdata",
    ];
    let name = name.to_lowercase();
    NAMES.contains(&name.as_str()) || name.starts_with("programfiles") || name.starts_with("commonprogram")
}

fn is_environment(key: &RegPath) -> bool {
    environment_keys().iter().any(|k| k.hive == key.hive && k.path.eq_ignore_ascii_case(&key.path))
}

/// Trecho de uma lista (como o `PATH`): a variável fica, sai só a pasta do programa.
pub fn check_path_entry(key: &RegPath, name: &str, entry: &str) -> Result<(), String> {
    let dir = Path::new(entry.trim().trim_matches('"'));
    if !is_environment(key) || name.is_empty() || entry.contains(';') || !dir.is_absolute() || is_within(dir, &windir())
    {
        return Err(format!("{key} [{name}] {entry}: entrada protegida"));
    }
    Ok(())
}

/// Valores isolados: as listas de inicialização e variáveis de ambiente de um programa.
pub fn check_value(key: &RegPath, name: &str) -> Result<(), String> {
    // Uma variável inteira só sai se guardar um único caminho.
    if is_environment(key) && !name.is_empty() && !system_variable(name) && !key.string(name).contains(';') {
        return Ok(());
    }
    let base = r"software\microsoft\windows\currentversion\run";
    let lower = key.path.to_lowercase();
    if name.is_empty() || (lower != base && lower != format!("{base}once")) {
        return Err(format!("{key} [{name}]: valor protegido"));
    }
    Ok(())
}

pub fn service_key(name: &str) -> Result<RegPath, String> {
    if name.is_empty() || name.contains(['\\', '/', '"']) {
        return Err(format!("nome de serviço inválido: {name}"));
    }
    Ok(RegPath::new(Hive::Hklm, false, format!(r"SYSTEM\CurrentControlSet\Services\{name}")))
}

pub fn check_service(name: &str) -> Result<(), String> {
    let image = service_key(name)?.string("ImagePath").to_lowercase();
    let windows = norm(&windir());
    if image.is_empty()
        || image.contains(&windows)
        || image.contains("%systemroot%")
        || image.contains(r"\systemroot\")
        || image.starts_with("system32")
    {
        return Err(format!("serviço {name}: pertence ao Windows ou é um driver"));
    }
    Ok(())
}

pub fn check_task(name: &str) -> Result<(), String> {
    let lower = name.to_lowercase();
    if !lower.starts_with('\\') || lower.starts_with(r"\microsoft\") || lower.contains("..") || lower.contains('"') {
        return Err(format!("tarefa {name}: protegida ou inválida"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::Source;

    fn other(location: &str) -> App {
        App {
            id: "x".into(),
            name: "Outro".into(),
            publisher: String::new(),
            version: String::new(),
            source: Source::Win32,
            location: Some(location.into()),
            uninstall_command: String::new(),
            key: None,
            package: String::new(),
            family: String::new(),
            ..App::default()
        }
    }

    #[test]
    fn blocks_system_and_generic_paths() {
        for p in [
            r"C:\",
            r"C:\Windows\System32\drivers",
            r"C:\Program Files",
            r"C:\Program Files\Common Files",
            r"C:\Users",
            r"C:\PROGRA~1\App",
            r"C:\Program Files\App\..\..\Windows",
            r"relativo\pasta",
            r"\\servidor\pasta\app",
        ] {
            assert!(check_path(Path::new(p), &[]).is_err(), "{p}");
        }
        assert!(check_path(&env_path("APPDATA").unwrap(), &[]).is_err());
        let users = env_path("USERPROFILE").unwrap().parent().unwrap().to_path_buf();
        assert!(check_path(&users.join("OutraPessoa"), &[]).is_err());
        assert!(check_path(&users.join(r"OutraPessoa\AppData\Roaming\App"), &[]).is_err());
        assert!(check_path(Path::new(r"C:\Program Files\AppInexistente"), &[]).is_ok());
    }

    #[test]
    fn allows_only_shortcuts_on_public_desktop() {
        let desktop = env_path("PUBLIC").unwrap().join("Desktop");
        assert!(check_path(&desktop.join("App.lnk"), &[]).is_ok());
        assert!(check_path(&desktop, &[]).is_err());
        assert!(check_path(&desktop.join("arquivo.docx"), &[]).is_err());
        assert!(check_path(&desktop.join(r"pasta\App.lnk"), &[]).is_err());
    }

    #[test]
    fn blocks_folder_used_by_another_app() {
        let others = [other(r"C:\Program Files\Empresa\Outro")];
        assert!(check_path(Path::new(r"C:\Program Files\Empresa"), &others).is_err());
        assert!(check_path(Path::new(r"C:\Program Files\Empresa\Meu"), &others).is_ok());
        // Local genérico de outro app não trava o resto.
        let generic = [other(r"C:\Program Files")];
        assert!(check_path(Path::new(r"C:\Program Files\Meu"), &generic).is_ok());
    }

    #[test]
    fn blocks_junctions() {
        let base = std::env::temp_dir().join(format!("lt-junction-{}", std::process::id()));
        std::fs::create_dir_all(base.join("real")).unwrap();
        let link = base.join("link");
        let mut c = crate::sys::system_exe("cmd.exe");
        c.args(["/c", "mklink", "/J"]).arg(&link).arg(base.join("real"));
        crate::sys::run(c).unwrap();
        // %TEMP% pode vir em nome curto; nesse caso a recusa acontece por outro motivo.
        assert!(check_path(&link, &[]).is_err());
        assert!(check_path(&link.join("dentro"), &[]).is_err());
        std::fs::remove_dir(&link).unwrap();
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn blocks_shared_registry_keys() {
        let k = |p: &str| RegPath::new(Hive::Hklm, false, p);
        for p in ["SOFTWARE", r"SOFTWARE\Microsoft\Windows", r"SOFTWARE\Classes\CLSID", r"SYSTEM\Select", UNINSTALL] {
            assert!(check_key(&k(p), &[]).is_err(), "{p}");
        }
        assert!(check_key(&k(r"SOFTWARE\Empresa\App"), &[]).is_ok());
        assert!(check_key(&k(&format!(r"{UNINSTALL}\MeuApp")), &[]).is_ok());
        assert!(check_value(&k(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Run"), "App").is_ok());
        assert!(check_value(&k(r"SOFTWARE\Empresa"), "App").is_err());
    }
}
