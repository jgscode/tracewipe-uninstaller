//! "Ativar ou desativar recursos do Windows".
use crate::sys;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Enabled,
    Disabled,
    /// Os arquivos não estão no computador.
    Absent,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Enabled => "Ativado",
            State::Disabled => "Desativado",
            State::Absent => "Ausente",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Feature {
    pub name: String,
    pub caption: String,
    pub state: State,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Raw {
    name: String,
    caption: Option<String>,
    install_state: u32,
}

fn parse(json: &str) -> Result<Vec<Feature>, String> {
    let raw: Vec<Raw> = serde_json::from_str(json.trim()).map_err(|e| e.to_string())?;
    let mut list: Vec<Feature> = raw
        .into_iter()
        .map(|r| Feature {
            caption: r.caption.filter(|c| !c.is_empty()).unwrap_or_else(|| r.name.clone()),
            name: r.name,
            state: match r.install_state {
                1 => State::Enabled,
                2 => State::Disabled,
                _ => State::Absent,
            },
        })
        .collect();
    // Ativados primeiro, depois por nome.
    list.sort_by_key(|f| (f.state != State::Enabled, f.caption.to_lowercase()));
    Ok(list)
}

/// Não exige administrador.
pub fn list() -> Result<Vec<Feature>, String> {
    parse(&sys::powershell(
        "ConvertTo-Json -Compress @(Get-CimInstance Win32_OptionalFeature | Select-Object Name,Caption,InstallState)",
    )?)
}

fn command(name: &str, enable: bool) -> Result<String, String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err(format!("nome de recurso inválido: {name}"));
    }
    let verb = if enable { "Enable" } else { "Disable" };
    Ok(format!("[string]({verb}-WindowsOptionalFeature -Online -NoRestart -FeatureName '{name}').RestartNeeded"))
}

/// Ativa ou desativa. Devolve se o Windows pede reinício.
pub fn set(name: &str, enable: bool) -> Result<bool, String> {
    if !sys::is_admin() {
        return Err("alterar recursos do Windows exige administrador".into());
    }
    Ok(sys::powershell(&command(name, enable)?)?.trim().eq_ignore_ascii_case("true"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_orders_features() {
        let json = r#"[{"Name":"b","Caption":null,"InstallState":2},{"Name":"a","Caption":"Zeta","InstallState":1}]"#;
        let list = parse(json).unwrap();
        assert_eq!((list[0].caption.as_str(), list[0].state), ("Zeta", State::Enabled));
        assert_eq!((list[1].caption.as_str(), list[1].state), ("b", State::Disabled));
    }

    #[test]
    fn rejects_injection_in_feature_name() {
        assert!(command("x'; Remove-Item C:\\", false).is_err());
        assert!(command("TelnetClient", false).unwrap().contains("Disable-WindowsOptionalFeature"));
    }

    #[test]
    fn lists_real_features_read_only() {
        assert!(!list().unwrap().is_empty());
    }
}
