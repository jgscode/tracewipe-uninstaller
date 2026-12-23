//! Último uso de cada programa, estimado pelos registros que o Windows mantém. Só leitura.
//!
//! Serviços, drivers, componentes e ferramentas de linha de comando podem não deixar registro:
//! não ter registro **não** quer dizer que o programa não é usado.
use crate::inventory::{App, Source};
use crate::protect::{check_path, is_within, norm};
use crate::scan;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sysinfo::{ProcessesToUpdate, System};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

/// Programas e atalhos abertos pelo Explorer (a área de trabalho e o menu Iniciar).
const USER_ASSIST: [&str; 2] = ["{CEBFF5CD-ACE2-4F4F-9178-9926F41749EA}", "{F4E57C4B-2036-45F0-A9AB-443BCFE33D9F}"];
/// O Prefetch guarda só o começo do nome do executável.
const PREFETCH_NAME: usize = 29;

#[derive(Debug, PartialEq)]
enum Ran {
    Exe(PathBuf),
    Shortcut(PathBuf),
    /// Família do pacote de um app da Store.
    Store(String),
    /// Nome do executável, em maiúsculas, como o Prefetch o guarda.
    Name(String),
}

pub struct Records {
    runs: Vec<(Ran, SystemTime)>,
}

fn rot13(text: &str) -> String {
    let turn = |c: char, base: u8| char::from((c as u8 - base + 13) % 26 + base);
    text.chars()
        .map(|c| match c {
            'a'..='z' => turn(c, b'a'),
            'A'..='Z' => turn(c, b'A'),
            _ => c,
        })
        .collect()
}

/// `FILETIME` plausível: depois de 2000 e não no futuro. O registro tem valores absurdos.
fn file_time(ticks: u64) -> Option<SystemTime> {
    const UNIX_IN_TICKS: u64 = 116_444_736_000_000_000;
    let time = UNIX_EPOCH + Duration::from_secs(ticks.checked_sub(UNIX_IN_TICKS)? / 10_000_000);
    let year_2000 = UNIX_EPOCH + Duration::from_secs(946_684_800);
    (time > year_2000 && time <= SystemTime::now() + Duration::from_secs(86_400)).then_some(time)
}

fn known_folder(guid: &str) -> Option<PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;
    let hex: String = guid.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    let id = windows_sys::core::GUID::from_u128(u128::from_str_radix(&hex, 16).ok().filter(|_| hex.len() == 32)?);
    let mut text = std::ptr::null_mut();
    // O Windows aloca o texto; ele é liberado aqui mesmo quando a chamada falha.
    unsafe {
        let ok = SHGetKnownFolderPath(&id, 0, std::ptr::null_mut(), &mut text) >= 0;
        let path = ok.then(|| {
            let len = (0..).take_while(|&i| *text.add(i) != 0).count();
            PathBuf::from(String::from_utf16_lossy(std::slice::from_raw_parts(text, len)))
        });
        CoTaskMemFree(text.cast());
        path
    }
}

/// O que um nome do UserAssist (já decifrado) representa.
fn assist_entry(name: &str) -> Option<Ran> {
    if name.starts_with("UEME_") {
        return None;
    }
    if let Some((family, _)) = name.split_once('!') {
        return Some(Ran::Store(family.to_lowercase()));
    }
    let path = match name.split_once("}\\") {
        Some((guid, rest)) if guid.starts_with('{') => known_folder(guid)?.join(rest),
        _ => PathBuf::from(name),
    };
    if !path.is_absolute() {
        return None;
    }
    let extension = path.extension()?.to_string_lossy().to_lowercase();
    match extension.as_str() {
        "exe" => Some(Ran::Exe(path)),
        "lnk" => Some(Ran::Shortcut(path)),
        _ => None,
    }
}

fn user_assist(runs: &mut Vec<(Ran, SystemTime)>) {
    let base = RegKey::predef(HKEY_CURRENT_USER);
    for group in USER_ASSIST {
        let path = format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\UserAssist\{group}\Count");
        let Ok(key) = base.open_subkey(path) else { continue };
        for (name, value) in key.enum_values().filter_map(Result::ok) {
            // A última execução fica nos bytes 60..68.
            let Some(ticks) = value.bytes.get(60..68) else { continue };
            let ticks = u64::from_le_bytes(ticks.try_into().unwrap_or_default());
            if let (Some(time), Some(ran)) = (file_time(ticks), assist_entry(&rot13(&name))) {
                runs.push((ran, time));
            }
        }
    }
}

fn prefetch(runs: &mut Vec<(Ran, SystemTime)>) {
    let windows = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_default();
    for file in scan::children(&windows.join("Prefetch")) {
        let name = file.file_name().unwrap_or_default().to_string_lossy().to_uppercase();
        // `NOME.EXE-1A2B3C4D.pf`
        let Some((exe, _)) = name.strip_suffix(".PF").and_then(|n| n.rsplit_once('-')) else { continue };
        if let Ok(time) = file.metadata().and_then(|m| m.modified()) {
            runs.push((Ran::Name(exe.to_string()), time));
        }
    }
}

fn running(runs: &mut Vec<(Ran, SystemTime)>) {
    let Ok(mut system) = System::new() else { return };
    system.refresh_processes(ProcessesToUpdate::All, true);
    let now = SystemTime::now();
    runs.extend(system.processes().values().filter_map(|p| p.exe()).map(|p| (Ran::Exe(p.into()), now)));
}

/// Nome que identifica o programa no Prefetch: nada de atualizador, desinstalador ou nome do Windows.
fn telling_name(exe: &Path) -> Option<String> {
    const NOISE: [&str; 7] = ["unins", "setup", "update", "install", "crash", "helper", "repair"];
    // Vêm dentro de muitos programas e rodam por conta própria.
    const SHARED: [&str; 6] = ["python.exe", "pythonw.exe", "node.exe", "java.exe", "javaw.exe", "ffmpeg.exe"];
    let name = exe.file_name()?.to_string_lossy().to_uppercase();
    let lower = name.to_lowercase();
    let windows = std::env::var_os("SystemRoot").map(PathBuf::from)?;
    let system = windows.join("System32").join(&name).exists() || windows.join(&name).exists();
    (lower.ends_with(".exe") && !system && !SHARED.contains(&lower.as_str()) && !NOISE.iter().any(|n| lower.contains(n)))
        .then(|| name.chars().take(PREFETCH_NAME).collect())
}

fn exe_names(dir: &Path, depth: usize, names: &mut HashSet<String>) {
    for path in scan::children(dir) {
        if path.is_dir() {
            if depth > 0 && !crate::protect::is_reparse(&path) {
                exe_names(&path, depth - 1, names);
            }
        } else if let Some(name) = telling_name(&path) {
            names.insert(name);
        }
    }
}

impl Records {
    pub fn collect() -> Self {
        let mut runs = Vec::new();
        user_assist(&mut runs);
        prefetch(&mut runs);
        running(&mut runs);
        Records { runs }
    }

    /// Registro mais antigo: antes disso não há como saber de nada.
    pub fn since(&self) -> Option<SystemTime> {
        self.runs.iter().map(|r| r.1).min()
    }

    /// Execução mais recente atribuída a cada programa, por `id`; sem registro, não aparece.
    pub fn last_uses(&self, apps: &[App]) -> HashMap<String, SystemTime> {
        let folders: Vec<_> = apps
            .iter()
            .enumerate()
            .map(|(index, app)| {
                let others: Vec<App> =
                    apps.iter().enumerate().filter(|(i, _)| *i != index).map(|(_, a)| a.clone()).collect();
                folder(app, &others)
            })
            .collect();
        let names: Vec<HashSet<String>> = folders
            .iter()
            .map(|dir| {
                let mut names = HashSet::new();
                if let Some(dir) = dir {
                    exe_names(dir, 3, &mut names);
                }
                names
            })
            .collect();
        // O Prefetch não diz o caminho: um nome que dois programas têm não identifica nenhum.
        let mut owners: HashMap<&String, usize> = HashMap::new();
        names.iter().flatten().for_each(|name| *owners.entry(name).or_default() += 1);
        apps.iter()
            .zip(&folders)
            .zip(&names)
            .filter_map(|((app, dir), names)| {
                let own = |name: &String| names.contains(name) && owners[name] == 1;
                Some((app.id.clone(), self.last_use(app, apps, dir.as_deref(), own)?))
            })
            .collect()
    }

    fn last_use(
        &self,
        app: &App,
        apps: &[App],
        dir: Option<&Path>,
        own_name: impl Fn(&String) -> bool,
    ) -> Option<SystemTime> {
        let family = app.family.to_lowercase();
        // Sem pasta certa, um atalho ou executável com o nome exato do programa também vale.
        let title = if app.source == Source::Store { String::new() } else { scan::simplify(&app.name) };
        let named = |p: &Path| {
            !title.is_empty() && p.file_stem().is_some_and(|s| scan::simplify(&s.to_string_lossy()) == title)
        };
        // Pastas de outros programas dentro desta não contam para ela.
        let nested: Vec<&PathBuf> = dir
            .map(|dir| {
                let others = apps.iter().filter(|a| a.id != app.id).filter_map(|a| a.location.as_ref());
                others.filter(|o| norm(o) != norm(dir) && is_within(o, dir)).collect()
            })
            .unwrap_or_default();
        let inside = |p: &Path| dir.is_some_and(|d| is_within(p, d)) && !nested.iter().any(|o| is_within(p, o));
        self.runs
            .iter()
            .filter(|(ran, _)| match ran {
                Ran::Exe(path) => inside(path),
                Ran::Shortcut(lnk) => {
                    named(lnk) || dir.is_some_and(|d| nested.is_empty() && scan::shortcut_mentions(lnk, d))
                }
                Ran::Store(used) => !family.is_empty() && *used == family,
                Ran::Name(name) => own_name(name) || named(Path::new(name)),
            })
            .map(|r| r.1)
            .max()
    }
}

/// Pasta cujos executáveis contam para o programa. Aqui nada é apagado: a declarada vale mesmo com
/// outro programa dentro dela, só não pode ser uma pasta genérica.
fn folder(app: &App, others: &[App]) -> Option<PathBuf> {
    let declared = app.location.clone().filter(|d| app.source == Source::Store || check_path(d, &[]).is_ok());
    declared.or_else(|| scan::location(app, others).map(|(dir, _)| dir))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_user_assist_names_and_rejects_absurd_dates() {
        assert_eq!(rot13(r"P:\Ncc\k.rkr!123"), r"C:\App\x.exe!123");
        assert_eq!(assist_entry("UEME_CTLSESSION"), None);
        assert_eq!(assist_entry("Familia_abc!App"), Some(Ran::Store("familia_abc".into())));
        let system = known_folder("{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}").unwrap();
        let entry = assist_entry(r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\cmd.exe").unwrap();
        assert_eq!(entry, Ran::Exe(system.join("cmd.exe")));
        // 1641, como visto no registro, e zero.
        assert_eq!(file_time(12_960_000_000_000_000), None);
        assert_eq!(file_time(0), None);
        assert!(file_time(134_000_000_000_000_000).is_some());
    }

    #[test]
    fn last_use_takes_the_latest_record_of_the_app() {
        let at = |days: u64| UNIX_EPOCH + Duration::from_secs(days * 86_400);
        let records = Records {
            runs: vec![(Ran::Store("abc".into()), at(10)), (Ran::Store("abc".into()), at(30)), (Ran::Store("x".into()), at(50))],
        };
        let app = App { id: "a".into(), source: Source::Store, family: "ABC".into(), ..App::default() };
        let other = App { id: "b".into(), ..App::default() };
        assert_eq!(records.last_uses(&[app, other]), HashMap::from([("a".into(), at(30))]));
        assert_eq!(records.since(), Some(at(10)));
        // Sem pasta conhecida, vale o nome exato do atalho ou do executável, não um parecido.
        let records = Records {
            runs: vec![
                (Ran::Shortcut(r"C:\Menu\Programa Teste.lnk".into()), at(5)),
                (Ran::Name("PROGRAMA TESTE.EXE".into()), at(7)),
                (Ran::Name("PROGRAMA.EXE".into()), at(9)),
            ],
        };
        let app = App { id: "a".into(), name: "Programa Teste 2.1 (x64)".into(), ..App::default() };
        assert_eq!(records.last_uses(&[app]), HashMap::from([("a".into(), at(7))]));
    }

    #[test]
    fn a_prefetch_name_shared_by_two_programs_dates_neither() {
        let base = std::env::temp_dir().join(format!("limpatotal-uso-{}", std::process::id()));
        let app = |id: &str, files: &[&str]| {
            let dir = base.join(id);
            std::fs::create_dir_all(&dir).unwrap();
            files.iter().for_each(|f| std::fs::write(dir.join(f), "").unwrap());
            App { id: id.into(), name: id.into(), location: Some(dir), ..App::default() }
        };
        let apps = [app("um", &["comum.exe", "soum.exe"]), app("dois", &["comum.exe", "python.exe"])];
        let at = UNIX_EPOCH + Duration::from_secs(86_400);
        let records = |name: &str| Records { runs: vec![(Ran::Name(name.into()), at)] };
        let found = ["COMUM.EXE", "PYTHON.EXE", "SOUM.EXE"].map(|n| records(n).last_uses(&apps));
        std::fs::remove_dir_all(base).unwrap();
        assert_eq!(found, [HashMap::new(), HashMap::new(), HashMap::from([("um".into(), at)])]);
    }
}
