<div align="center">

<img src="assets/tracewipe.png" alt="Ícone do TraceWipe" width="112">

# TraceWipe

**Desinstale de verdade.** O desinstalador para Windows que também procura o que ficou para trás.

![Windows 10 e 11](https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4)
![Rust](https://img.shields.io/badge/Rust-2024-000000?logo=rust)
![Licença MIT](https://img.shields.io/badge/licen%C3%A7a-MIT-green)
![Versão 0.1.0](https://img.shields.io/badge/vers%C3%A3o-0.1.0-blue)

[Instalação](#instalação) · [Recursos](#o-que-ele-faz) · [Segurança](#segurança) · [Agentes de IA](#agentes-de-ia-mcp) · [Limites](#limites)

</div>

---

Desinstaladores costumam deixar pastas, chaves de registro, serviços, tarefas, atalhos e variáveis de
ambiente. O TraceWipe roda o desinstalador oficial, procura essas sobras, mostra **por que** cada item
foi encontrado e qual o **risco** de removê-lo. Nada é apagado sem você aprovar.

## O que ele faz

| | |
|---|---|
| 📦 **Todos os programas** | Clássicos, MSI e apps da Microsoft Store, com versão, empresa, tamanho e data; e os recursos opcionais do Windows |
| 🔎 **Sobras** | Pastas, registro, serviços, tarefas, atalhos, protocolos, menus de contexto, componentes COM, variáveis e trechos do `PATH` |
| 👀 **Prévia** | Veja os resíduos antes de desinstalar, sem remover nada |
| 🚦 **Risco** | Baixo, médio e alto; só o baixo vem marcado, e projetos (`.git`) ficam em "Preservar" |
| ⚙️ **Configurações** | Pasta da quarentena, início com o Windows, bandeja do sistema, backup padrão e tema |
| ♻️ **Backup à escolha** | Por padrão apaga de vez e libera o espaço; se quiser voltar atrás, quarentena restaurável e/ou ponto de restauração |
| 🧱 **Bloqueios** | Acha processos, serviços e inicialização que travam a desinstalação e sugere a saída |
| 🎥 **Instalação monitorada** | Registra o que um instalador cria, direto do menu de botão direito |
| 🕰️ **Último uso** | Filtra programas parados há muito tempo (estimativa) |
| 🤖 **Agentes de IA** | Servidor MCP, somente leitura por padrão |

## Instalação

Baixe `TraceWipe-<versão>-setup.exe` na página de
[releases](https://github.com/jgscode/tracewipe-uninstaller/releases) e execute. O app pede
administrador. O instalador ainda não é assinado, então o SmartScreen pode exibir um alerta.

### Compilar do código

Precisa do [Rust](https://rustup.rs) (toolchain MSVC) e, para o instalador, do
[Inno Setup 6](https://jrsoftware.org/isinfo.php).

```powershell
cargo build --release              # target\release\tracewipe.exe e tracewipe-mcp.exe
.\installer\build.ps1              # target\installer\TraceWipe-<versão>-setup.exe
cargo test
```

O build de depuração (`cargo build`) não pede administrador.

## Segurança

- Toda ação destrutiva pede confirmação: **Sim (Enter)** ou **Não (Esc)**.
- Uma barreira central recusa pastas do Windows, raízes do perfil, junctions e pastas de outros programas.
- **O padrão da janela é sem backup:** o que for removido não volta. Marque "Quarentena" para poder restaurar.
- A quarentena só apaga a origem depois de conferir a cópia, e restaurar não sobrescreve nada.
- Produtos da Microsoft marcados como não removíveis ficam protegidos.

## Agentes de IA (MCP)

`tracewipe-mcp.exe` expõe o mesmo núcleo por stdio:

```powershell
claude mcp add tracewipe -- "C:\Program Files\TraceWipe\tracewipe-mcp.exe"
```

Ferramentas: `list_apps`, `scan_leftovers`, `list_blockers`, `uninstall_app`, `remove_leftovers`,
`resolve_blocker`, `list_backups`, `restore_backup`, `monitor_start`, `monitor_finish`.

Sem `--permitir-alteracoes`, é somente leitura. Com ele, desinstalar, remover e resolver bloqueios abrem
uma janela do Windows que só **uma pessoa** aprova, com "Não" selecionado. A remoção aceita apenas itens
de um plano de varredura e sempre usa a quarentena.

## Limites

- Não há garantia de "todos os rastros": os resíduos são deduzidos por pasta, nome e fabricante, ou pelo
  monitor. Documentos, Prefetch, logs de eventos e Amcache não são tocados.
- Não são tratados: regras de firewall, o valor padrão das extensões (`.ext`), `TypeLib`, `Interface`,
  `AppID`, `RegisteredApplications` nem caminhos de registro escritos com `%VAR%`.
- O ponto de restauração não recupera documentos nem AppData, e o Windows limita a um por 24 h.
- Sem backup (o padrão), a remoção é definitiva. Com quarentena, o espaço só é liberado quando o
  backup é excluído.
- "Marcar todos" não inclui o grupo "Preservar".
- "Último uso" é uma estimativa pelos registros do Windows. Sem registro não quer dizer sem uso, e o que
  inicia com o Windows parece sempre recente.
- O backup do registro não preserva permissões das chaves. Serviço restaurado exige reinício.
- Se a elevação usar a senha de outra conta, HKCU e AppData serão os dela.
- Os backups ficam em `%ProgramFiles%\TraceWipe\dados` (elevado) ou `%LOCALAPPDATA%\TraceWipe\dados`, ou em `TraceWipe` dentro da pasta escolhida em Configurações. O desinstalador só oferece apagar `dados`; uma quarentena em outro disco permanece.
  Desinstalar o TraceWipe os mantém, a menos que você peça o contrário.

## Licença

[MIT](LICENSE) © 2026 Jeferson G Silva
