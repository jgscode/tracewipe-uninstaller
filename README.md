# LimpaTotal

Desinstalador para Windows 10/11: roda o desinstalador oficial, procura resíduos e remove o que você aprovar.

```
cargo build --release
```

- `target\release\limpatotal.exe`: janela gráfica (pede administrador; o build de depuração não pede).
- `target\release\limpatotal-mcp.exe`: servidor MCP para agentes de IA.

## A janela

- **Recursos do Windows:** os de "Ativar ou desativar recursos do Windows", com desativar e
  reativar. Recursos opcionais de Configurações (capabilities) não entram.
- **Programas** (clássicos) e **Store:** ícone, nome, versão, empresa, tamanho, plataforma, data de instalação, site e
  comentário, com busca por campo. `~` marca valor medido ou estimado; vazio é dado que o
  programa não informa.
- **Ver resíduos (sem remover):** prévia do que sobraria, antes de desinstalar.
- **Monitor:** ativa "Instalação Monitorada" no menu de contexto de `.exe` e `.msi` (no Windows 11,
  em "Mostrar mais opções") ou escolhe o instalador pela própria aba. O instalador herda a
  elevação do LimpaTotal; alguns instaladores por usuário se comportam de outro modo.
  Desative o menu antes de apagar o LimpaTotal.

## Uso por agentes (MCP, stdio)

```
claude mcp add limpatotal -- C:\caminho\do\repositorio\target\release\limpatotal-mcp.exe
```

Sem argumentos o servidor só lê. Para permitir alterações, acrescente `--permitir-alteracoes`
depois do caminho. Para operar em programas da máquina toda, o cliente MCP precisa estar em um
terminal de administrador.

Ferramentas: `list_apps`, `find_blockers`, `scan_leftovers`, `uninstall_app`, `remove_leftovers`,
`resolve_blocker`, `list_backups`, `restore_backup`, `monitor_start`, `monitor_finish`.
Desinstalar, remover resíduos e resolver bloqueios abrem uma janela do Windows que só a pessoa
aprova; "Não" vem selecionado. A remoção só aceita itens de um plano de varredura e sempre usa quarentena. Reiniciar o
computador e esvaziar backups só existem na janela.

## Limites

- Não há garantia de "todos os rastros": os resíduos são deduzidos por pasta, nome e fabricante,
  ou pelo monitor. Documentos, Prefetch, logs de eventos e Amcache não são tocados.
- Com o backup em "Nenhum", a remoção é definitiva. Com quarentena, o espaço em disco só é
  liberado quando o backup é excluído.
- "Marcar todos" não inclui o grupo "Preservar", marcado item a item.
- O filtro "Último uso" é uma estimativa pelos registros do Windows (Explorer e Prefetch), que
  começam quando o sistema os criou. Sem registro não quer dizer sem uso, e o que inicia com o
  Windows ou roda em segundo plano parece sempre recente.
- O ponto de restauração não recupera documentos nem AppData, e o Windows limita a um por 24 h.
- Produtos da Microsoft marcados como não removíveis (`NoRemove`, como o Edge) aparecem como
  protegidos: a janela e o MCP não os desinstalam nem forçam a remoção.
- Cada resíduo tem um risco. Só o baixo vem marcado. O alto fica no grupo "Preservar": projetos
  (pastas com `.git`) e pastas vizinhas da instalação, fora dos locais padrão, que citam o nome
  do programa. Vizinhas soltas na raiz de um disco (`D:\Algo`) não são listadas.
- Além das chaves com o nome do programa, a varredura acha protocolos, tipos de arquivo, menus de
  contexto e componentes COM que só executam arquivos da pasta dele, e variáveis de ambiente que
  apontam para ela. No `PATH` e em outras listas sai só o trecho; ao restaurar, ele volta no fim.
  Tudo isso vem desmarcado. Não são tratados: regras de firewall, o valor padrão das extensões
  (`.ext`), `TypeLib`, `Interface`, `AppID`, `RegisteredApplications` nem caminhos escritos com `%VAR%`.
- O backup do registro não preserva permissões das chaves. Serviço restaurado exige reinício.
- Se a elevação usar a senha de outra conta, HKCU e AppData serão os dela, não os seus.
- "Reiniciar e tentar de novo" cria uma tarefa elevada que aponta para o executável. Instale-o em
  uma pasta que só administradores possam alterar, como `Arquivos de Programas`.
- A quarentena fica em `%ProgramFiles%\LimpaTotal\dados` (elevado) ou `%LOCALAPPDATA%\LimpaTotal\dados`.
  Sessões elevadas e não elevadas não se enxergam.
