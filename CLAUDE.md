# TraceWipe

Desinstalador para Windows 10/11 em Rust, no estilo do Revo Uninstaller: roda o desinstalador
oficial, procura resíduos e remove o que a pessoa aprovar. Tem janela gráfica (egui) e um
servidor MCP para agentes de IA sobre o mesmo núcleo.

A interface, os comentários e a documentação são em **português**; o `README.md`, os textos de release e as
mensagens de commit, em inglês.

**Confira no código antes de afirmar**: se algo aqui divergir do repositório, o repositório vale,
e este arquivo deve ser corrigido.

## Manter este arquivo atualizado

Toda implementação, correção de comportamento ou mudança de arquitetura atualiza este arquivo **no
mesmo trabalho**, antes de dar a tarefa por concluída:

- acrescente o que passou a existir em "Implementado" (o que o usuário do app percebe, com o
  commit ou a data);
- ajuste "Requisitos", o mapa do código, os invariantes e a contagem de testes, se mudaram;
- mova para "Nunca verificado" o que foi entregue sem teste de ponta a ponta, e tire de
  "Pendências" o que foi resolvido.

## Requisitos do produto

Não remova nem mude o comportamento destes sem decisão explícita.

- Desinstalação de programas clássicos e da Microsoft Store, remoção forçada e monitor de
  instalação opcional.
- Backup **opcional**: o padrão é sem backup (quem desinstala quer liberar espaço); quarentena, ponto
  de restauração ou os dois à escolha. A escolha fica em destaque, num quadro, dizendo o efeito.
- Na tela de resíduos: "Marcar todos" e o espaço ocupado por cada arquivo ou pasta.
- Detectar o que impede a desinstalação e sugerir soluções (encerrar processo, desativar
  inicialização, reiniciar e tentar de novo).
- Controle por agentes de IA (MCP).
- Lista com ícone, nome, versão, empresa, tamanho, plataforma, site, comentário e data de
  instalação, com busca por campo.
- Prévia de resíduos antes de desinstalar, sem remover nada.
- Filtros da lista num único menu "Filtros", à direita da busca; o primeiro é "Último uso". Filtro
  só lista: não marca nem sugere desinstalar. Depois dele, "Unidades" ("Rótulo (Z:)", uma ou mais).
- Monitor: "Instalação Monitorada" no menu de contexto do Explorer, com ícone, e escolha do
  arquivo instalador pela própria aba.
- Abas App, Resíduos, Backups e Monitor; dentro de App, uma barra lateral com botões grandes de ícone e
  dica: Normais, Microsoft Store e Recursos do Windows.
- Coluna "Local" (pasta de instalação) depois de "Tamanho". As colunas mudam de lugar arrastando o título,
  e a ordem fica gravada; o ícone e o "Nome" ficam sempre primeiro. O título inteiro da célula é o botão.
- Página de Configurações: caminho da quarentena, iniciar com o Windows, iniciar minimizado, fechar para
  a bandeja, minimizar para a bandeja, backup padrão e tema. Sem opção de desligar confirmações.
- Toda ação destrutiva pede confirmação: **Sim (Enter) / Não (Esc)**.
- Menu de botão direito na lista, aviso central enquanto o desinstalador abre, nível de risco em
  cada resíduo e espaçamento coerente, sem exagero.

## Implementado

Até 2026-12-25 (versão 0.2.1). O detalhe de cada item está no `git log`.

| Área | O que existe | Commits |
|---|---|---|
| Inventário | clássicos, MSI e Store; ícone, tamanho, versão, plataforma, empresa, site, comentário, data; busca por campo | `99e137f`, `0afbb36` |
| Remoção | proteção central, quarentena com restauração, ponto de restauração | `d5355cb` |
| Desinstalação | desinstalador oficial, varredura de resíduos, prévia sem remover, remoção forçada | `73d13b2`, `0afbb36` |
| Bloqueios | processos, serviços, inicialização; reiniciar e tentar de novo | `3750256` |
| Monitor | antes/depois de instalar; "Instalação Monitorada" no Explorer; escolha do instalador | `b3a1102`, `0afbb36` |
| Agentes | servidor MCP, somente leitura por padrão, aprovação da pessoa | `33a720c` |
| Janela | abas e sub-abas; recursos do Windows (ativar/desativar); confirmação Sim/Não | `acba9ad`, `f32850c`, `bcdc7c8` |
| Desenho | tema claro/escuro, painel de detalhes, ordenação, estados vazios, foco visível, espaçamento | `fe85b35`, `715241e`, `7e8a907` |
| Uso | menu de botão direito na lista; aviso central enquanto trabalha | `a265e91`, `f1e7681` |
| Proteção | produtos da Microsoft não removíveis bloqueados; Edge sem entrada duplicada | `17b2d21`, `a3cdbf3` |
| Risco | baixo/médio/alto; grupo "Preservar" para projetos e pastas vizinhas | `d4dcdb6`, `d3eca7f` |
| Sobras | chaves de fabricante, protocolos, tipos de arquivo, menus de contexto, CLSID, variáveis de ambiente e trechos do `PATH` | `280a2ac`, `02d7f82`, `2aea0a3`, `64bd387` |
| Backup "Nenhum" | padrão da janela; apaga de vez, com aviso na tela, no botão e na confirmação | `fde62d6` |
| Marcar todos | marca todos os resíduos, menos o grupo "Preservar" e pastas que o contêm | `04746e4` |
| Espaço | tamanho de cada arquivo ou pasta, medido em segundo plano, e total dos marcados | 2026-12-23 |
| Último uso | estimativa por UserAssist, Prefetch e processos abertos; filtro, coluna e detalhe | `4905034`, 2026-12-23 |
| Configurações | gravadas em `dados\config.json`; quarentena em outro disco, tarefa de início, tema, backup padrão | 0.2.0 |
| Bandeja | fechar/minimizar para a bandeja; uma instância só (a segunda abertura mostra a primeira) | 0.2.0 |
| Sobre | versão, autor, licença, repositório e pasta de dados (vêm do `Cargo.toml`) | 0.1.0 |
| Instalador | Inno Setup; mantém os backups ao desinstalar; o app não desinstala a si mesmo | 0.1.0 |
| Lista | barra lateral de categorias; coluna "Local"; título inteiro clicável; arrastar colunas, com a ordem gravada | 2026-12-25 |
| Filtro "Unidades" | lista as unidades com programas instalados; marcar uma ou mais | 2026-12-25 |

## Comandos

```
cargo build                    # depuração: não pede administrador
cargo build --release          # tracewipe.exe (pede administrador) e tracewipe-mcp.exe
cargo test                     # em 2026-12-25: 40 na biblioteca + 8 na janela
cargo clippy --all-targets     # precisa ficar sem avisos
.\installer\build.ps1          # instalador em target\installer (exige Inno Setup 6)
```

- O release falha com "Acesso negado (os error 5)" se o app estiver aberto. **Peça para fechar;
  não encerre o processo**, pode haver trabalho em andamento.
- O manifesto de administrador é só do `tracewipe` em release (`build.rs`). Não o ponha no MCP
  nem nos testes: falhariam com o erro 740.
- Não há `rustfmt.toml`; as linhas vão até cerca de 120 colunas. Siga o estilo vizinho.
- Versões: Rust edição 2024, `eframe`/`egui_extras` 0.38, `windows-sys` 0.101, `winreg` 0.56,
  `sysinfo` 0.40 (`System::new()` devolve `Result`). Para dúvidas de API do egui, leia o código
  em `~/.cargo/registry/src/*/egui-0.38.1/`; documentação da `main` pode divergir.

## Git

- Versão no `Cargo.toml`; cada versão publicada ganha tag anotada `vX.Y.Z` em `main`. Licença MIT.
- O remoto e o push são decisão do dono do repositório.
- Trabalho em `dev`; `main` avança por fast-forward quando build, testes e clippy passam.
- Um commit por unidade lógica: `<type>(<scope>): <descrição>`, inglês, imperativo, até 50
  caracteres, sem corpo salvo necessidade. Adicione os arquivos pelo nome, nunca `git add .`.

## Mapa do código

`src/lib.rs` é o núcleo, usado pelos dois binários.

| Arquivo | Responsabilidade |
|---|---|
| `inventory.rs` | `App` e a listagem: chaves `Uninstall` (clássicos/MSI) e Appx (Store) |
| `uninstall.rs` | executa o desinstalador, espera a árvore de processos, `Outcome` |
| `scan.rs` | resíduos, `Confidence`, `Risk`, `Residue` |
| `refs.rs` | registros que apontam para a pasta: protocolos, ProgIDs, verbos, CLSID, variáveis |
| `protect.rs` | **barreira** entre sugestão e exclusão (caminhos, chaves, serviços, tarefas) |
| `remove.rs` | **único módulo que apaga**; quarentena, manifesto, restauração |
| `blockers.rs` | processos, serviços e inicialização que travam a desinstalação |
| `monitor.rs` | fotografia antes/depois de uma instalação |
| `shell.rs` | verbo do menu de contexto (HKCU, `.exe`/`.msi`) |
| `features.rs` | recursos opcionais do Windows (PowerShell) |
| `usage.rs` | último uso estimado de cada programa (só leitura) |
| `settings.rs` | preferências e locais de quarentena |
| `gui/preferences.rs` | página de Configurações |
| `gui/tray.rs` | ícone na bandeja e instância única |
| `media.rs` | ícones, plataforma do PE, tamanho de pasta |
| `sys.rs` | elevação, pasta de dados, ponto de restauração, reinício com retomada |
| `mcp.rs` | servidor MCP (JSON-RPC por stdio, escrito à mão) |
| `installer/` | `tracewipe.iss` e `build.ps1`; o `AppId` tem de ser igual a `inventory::APP_ID` |
| `main.rs` | janela; argumentos `--retomar` e `--monitorar "instalador"` |
| `gui.rs` | estado, ações, navegação, diálogos, testes da janela |
| `gui/views.rs` | as telas (só desenham e chamam ações de `gui.rs`) |
| `gui/columns.rs` | colunas da lista, ordem escolhida e cabeçalho (ordenar e arrastar) |
| `gui/filters.rs` | menu "Filtros"; filtro novo = campo em `Filters`, `matches`, `chips` e seção em `menu` |
| `gui/theme.rs` | cores claro/escuro, fontes do Windows, espaçamento, componentes |

Pasta de dados (quarentena e monitor): `%ProgramFiles%\TraceWipe\dados` quando elevado
(com ACL só para administradores), senão `%LOCALAPPDATA%\TraceWipe\dados`. Um `cargo run` de um terminal
elevado usa a de `Program Files`: ao testar configurações, confira qual vale e apague o `config.json` depois.

## Regras de segurança (invariantes)

Um erro aqui apaga dados de verdade.

1. Nada é apagado fora de `remove.rs`, e todo alvo passa por `protect.rs`: raízes do sistema e
   do perfil, junctions, pastas de outros programas, outros perfis e o próprio TraceWipe são
   recusados. Caminho com menos de dois níveis (`D:\Algo`) também.
2. `uninstall_and_scan` lê a pasta de instalação **antes** de desinstalar. A varredura só roda se
   `Outcome::allows_scan()`.
3. Quarentena entre discos: copia, confere tamanhos e só então apaga. Cópia que falha mantém a
   origem. O manifesto é gravado antes da ação.
4. Risco (`Residue::risk`): **Alto** = `keep` (categoria "Preservar": pasta com `.git`, ou pasta
   vizinha da instalação, fora dos locais padrão, com o nome do programa); **Baixo** = confiança
   alta e sem dados pessoais; o resto é **Médio**. **Só o baixo vem marcado.** Itens "Preservar"
   marcados geram aviso "ATENÇÃO" na confirmação (janela e MCP). "Marcar todos" e "Marcar
   recomendados" nunca marcam "Preservar" nem a pasta que o contém (`holds_kept`), e a confirmação cita
   os que iriam junto (`endangered`). `Backup::None` apaga sem cópia e só existe na janela; o MCP usa sempre
   quarentena. Com quarentena nenhum espaço é liberado até o backup ser excluído, e a tela diz isso.
5. `App::protected` = `NoRemove=1` **e** `Publisher == "Microsoft Corporation"` (por exemplo, o Edge).
   `ensure_removable()` recusa desinstalar e forçar; a janela e o MCP o respeitam. `NoRemove`
   é gravado por cada instalador, por isso não bloqueia terceiros. O pacote Appx gêmeo de um
   protegido é omitido da lista (`add_store`).
6. MCP é somente leitura sem `--permitir-alteracoes`. Desinstalar, remover e resolver bloqueio
   pedem aprovação da pessoa numa janela do Windows com "Não" padrão. Remoção só aceita itens
   de um plano e sempre usa quarentena. Prévia não gera plano.
7. Confirmação na janela: `answer()` em `gui.rs` ignora tecla repetida, e Enter sobre "Não"
   recusa. Não troque por `button.clicked()` apenas.
8. Caminho vindo do registro só é aberto no Explorer se for **pasta** (arquivo seria
   executado); site só `http(s)`. Abrir pelo `explorer.exe` evita herdar a elevação.
9. `Software\Classes` só sai nos formatos de `protect::class_shape` e se tudo o que a chave executa
   estiver fora do Windows e de outros programas; extensões, `TypeLib`, `Interface` e `AppID` nunca.
   O monitor não oferece classes. Variável inteira só sai se não for do sistema nem uma lista; de
   lista (`PATH`) sai só o trecho (`Target::PathEntry`), preservando o tipo do valor.
   **Teste nunca escreve no `PATH` real.**
10. `work()` substitui `busy`: nenhum botão que dispare trabalho pode ficar clicável enquanto há
   outro em andamento (hoje: `add_enabled_ui` no painel central e o aviso modal `notice`).

11. A quarentena pode ir para `<escolhida>\TraceWipe` (`settings.rs`): só disco fixo NTFS, sem junction,
    fora do Windows e, elevado, fora dos perfis. A ACL restrita vai **só na subpasta**, nunca na pasta
    escolhida. Trocar de local não move nada: os anteriores continuam listados e protegidos
    (`protect::keep`). A marca `tracewipe.quarentena` não basta: elevado, a subpasta precisa **pertencer aos
    Administradores** (`sys::owned_by_admins`), senão um programa comum plantaria um manifesto falso; subpasta
    existente que não criamos é recusada. Local inacessível é erro, nunca volta ao padrão em silêncio. Monitor, `retomar.txt`
    e `config.json` ficam sempre em `dados`.
12. "Iniciar com o Windows" é tarefa agendada com privilégio alto, só com o `.exe` em Arquivos de Programas.
    O estado exibido vem da tarefa real, não do JSON. Não troque por chave `Run`.
13. Sem ícone na bandeja a janela nunca é escondida.

## Interface

- **"Sem registro de uso" nunca é "não usado".** Os prazos só incluem quem tem data conhecida;
  serviços, drivers, componentes e ferramentas de linha de comando podem não deixar registro. A data de
  instalação não entra na regra (muda a cada atualização).
- Espaçamento em `theme.rs`: `EDGE` 16, `BLOCK` 12, `ITEM` 8. Painéis usam `theme::page`.
- Botão preenchido: `theme::primary` / `theme::danger`. No egui 0.38 o **foco usa o estilo
  `active`**; o contorno de foco fica ali.
- Aba ativa precisa de `frame_when_inactive(selected)`, senão o destaque não aparece.
- Controles personalizados precisam ser acessíveis (botões comuns; `CollapsingHeader` não expõe
  clique à automação).
- Segue o tema claro/escuro do sistema. Verifique os dois e a janela mínima (760×600).
- A largura de coluna do `egui_extras` é por posição: o `id_salt` é a lista de colunas visíveis. Coluna nova
  = variante em `Col` e um braço no corpo da tabela. A ordem é gravada como texto (`settings.columns`):
  um enum faria uma chave desconhecida invalidar o `config.json` inteiro.
- Ao abrir o painel de detalhes a tabela troca de colunas e de `id_salt`; por isso o clique
  direito não seleciona a linha (o menu fecharia).
- O log é o único lugar com o resultado das ações: fica no rodapé e abre sozinho em falha.

## Testar a janela

- Use o build de depuração. Com o app instalado aberto, a segunda abertura só o mostra: passe `--retomar` (só sem `retomar.txt` na pasta de dados, que ele consome).
- Navegação por UI Automation (nomes dos botões) e captura com
  `PrintWindow`; mensagens de janela postadas não chegam ao app. Para clique direito, um
  `raw_input_hook` temporário injeta o evento (remova antes de commitar).
- A janela de teste pode receber teclas de quem está usando a máquina: envie-a para o fundo sem
  ativar, e confira se o que aparece na captura foi mesmo digitado pelo teste.
- **Nunca acione "Remover", "Sim" numa desinstalação, reinício ou recursos do Windows** para
  testar. Seguros: "Ver resíduos (sem remover)", navegar, abrir diálogo e responder "Não".
- Capturas mostram os programas instalados na máquina: não as versione.
- MCP em somente leitura (`list_apps`, `scan_leftovers`) serve para conferir o núcleo em dados
  reais.

## Nunca verificado de ponta a ponta

Instalador: testado só em modo silencioso numa pasta temporária (instala, cria atalho e entrada,
desinstala e mantém `dados`). O assistente com janelas, o "abrir ao concluir" e a pergunta sobre
excluir backups não foram testados.
Desinstalação real (clássica, MSI, Store) e remoção real pela janela; ponto de restauração;
reiniciar e retomar; restaurar serviço ou tarefa; monitorar um `.msi` real; seletor de arquivo;
UAC a partir do Explorer; ativar/desativar recurso do Windows; teclas Enter/Esc físicas no
diálogo (só teste unitário); redirecionamento para os bloqueios quando a desinstalação falha; remoção de classes e variáveis
de programas reais (só chaves e variáveis de teste); remoção sem backup pela janela (só teste do
núcleo, em pasta temporária).
Também: criar a tarefa de início pelo app instalado (só o comando foi testado, com outro nome), o início no
logon, clique e menu do ícone da bandeja (inclusive "Sair") e o seletor da pasta de quarentena.
Lista: arrastar coluna e redimensionar foram testados com eventos injetados, não com o mouse; a dica da barra
lateral, o uso por teclado dos títulos a linha de inserção durante o arraste, o duplo clique na divisória e a
coluna "Último uso" reordenada não foram testados.
Não diga que funcionam sem testar.

## Pendências conhecidas

- Abrir um instalador monitorado com o app já na bandeja cria uma segunda instância (e um segundo ícone).
- "Último uso" é estimativa: vem do perfil da conta que elevou, o Prefetch casa só pelo nome do
  executável (nome repetido entre programas é descartado) e o que inicia com o Windows ou roda em
  segundo plano parece sempre recente.
- A varredura não cobre regras de firewall, valor padrão de extensões (`.ext`), `TypeLib`,
  `Interface`, `AppID`, `RegisteredApplications` nem caminhos de registro escritos com `%VAR%`.
- A varredura leva cerca de 0,65 s por programa em release (medido em 109 programas).
- Tamanho medido pode contar pasta aninhada duas vezes (suspeita ainda não confirmada: um jogo
  instalado dentro da pasta do próprio launcher). Por isso não há total de espaço na lista.
- Pastas com o nome do programa soltas na raiz de um disco não são listadas.
- Só o `HKCU`/perfil da conta que elevou é visto. Programas portáteis não aparecem.
- "Todos os rastros" não é garantido; ver "Limites" no `README.md`.
