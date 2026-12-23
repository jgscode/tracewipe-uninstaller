# LimpaTotal

Desinstalador para Windows 10/11 em Rust, no estilo do Revo Uninstaller: roda o desinstalador
oficial, procura resíduos e remove o que a pessoa aprovar. Tem janela gráfica (egui) e um
servidor MCP para agentes de IA sobre o mesmo núcleo.

Este arquivo descreve o estado em 2026-12-23. **Confira no código antes de afirmar**: se algo
aqui divergir do repositório, o repositório vale, e este arquivo deve ser corrigido.

## Trabalhando com o usuário

- Responda em **português**. As mensagens dele são curtas e informais.
- `exec` = compile o release e abra o app (se já não houver uma janela aberta).
- Ele pediu, no começo, que incoerências do pedido fossem apontadas e que se perguntasse antes
  de implementar mudanças grandes.
- Ele **usa o PC enquanto você trabalha**, às vezes desinstalando programas. Ver "Testar a janela".
- Costuma guardar em `D:` o que deve sobreviver à formatação do Windows.
- Figma não estava disponível; o desenho é feito direto no egui.

## O que ele pediu (não desfaça sem pedido)

- GUI, desinstalador clássico + Microsoft Store, remoção forçada, monitor de instalação opcional.
- Backup à escolha: quarentena própria, ponto de restauração do Windows, ou os dois.
- Detectar o que impede a desinstalação e sugerir soluções (encerrar processo, desativar
  inicialização, reiniciar e tentar de novo).
- Controle por agentes de IA (MCP).
- Lista com ícone, tamanho, versão, plataforma, empresa, site, comentário, data; "Buscar por" campo.
- Prévia de resíduos antes de desinstalar.
- Monitor: "Instalação Monitorada" no menu de contexto do Explorer, com ícone, e escolha do
  arquivo instalador.
- Aba **App** com sub-abas **Normais | Microsoft Store | Recursos do Windows**. Abas: App,
  Resíduos, Backups, Monitor.
- Toda ação destrutiva pede confirmação: **Sim (Enter) / Não (Esc)**.
- Menu de botão direito na lista, aviso central enquanto o desinstalador abre, níveis de risco
  nos resíduos, espaçamento coerente e sem exagero.

## Comandos

```
cargo build                    # depuração: não pede administrador
cargo build --release          # limpatotal.exe (pede administrador) e limpatotal-mcp.exe
cargo test                     # em 2026-12-23: 30 na biblioteca + 2 na janela
cargo clippy --all-targets     # precisa ficar sem avisos
```

- O release falha com "Acesso negado (os error 5)" se o app estiver aberto. **Peça para fechar;
  não encerre o processo**, pode haver trabalho em andamento.
- O manifesto de administrador é só do `limpatotal` em release (`build.rs`). Não o ponha no MCP
  nem nos testes: falhariam com o erro 740.
- O projeto não usa `rustfmt` de forma imposta; há linhas até ~120 colunas. Siga o estilo vizinho.
- Versões: Rust edição 2024, `eframe`/`egui_extras` 0.38, `windows-sys` 0.101, `winreg` 0.56,
  `sysinfo` 0.40 (`System::new()` devolve `Result`). Para dúvidas de API do egui, leia o código
  em `~/.cargo/registry/src/*/egui-0.38.1/`; documentação da `main` pode divergir.

## Git

- Sem repositório remoto. **Push e publicação não foram autorizados.**
- O usuário delegou quando commitar e como organizar os branches (só neste projeto): commit em
  `dev` por unidade lógica verificada; `main` avança por fast-forward quando build, testes e
  clippy passam.
- `<type>(<scope>): <descrição>`, inglês, imperativo, até 50 caracteres, sem corpo salvo
  necessidade. Nunca `git add .`. Termine com a linha `Co-Authored-By` indicada pela sessão.

## Mapa do código

`src/lib.rs` é o núcleo, usado pelos dois binários.

| Arquivo | Responsabilidade |
|---|---|
| `inventory.rs` | `App` e a listagem: chaves `Uninstall` (clássicos/MSI) e Appx (Store) |
| `uninstall.rs` | executa o desinstalador, espera a árvore de processos, `Outcome` |
| `scan.rs` | resíduos, `Confidence`, `Risk`, `Residue` |
| `protect.rs` | **barreira** entre sugestão e exclusão (caminhos, chaves, serviços, tarefas) |
| `remove.rs` | **único módulo que apaga**; quarentena, manifesto, restauração |
| `blockers.rs` | processos, serviços e inicialização que travam a desinstalação |
| `monitor.rs` | fotografia antes/depois de uma instalação |
| `shell.rs` | verbo do menu de contexto (HKCU, `.exe`/`.msi`) |
| `features.rs` | recursos opcionais do Windows (PowerShell) |
| `media.rs` | ícones, plataforma do PE, tamanho de pasta |
| `sys.rs` | elevação, pasta de dados, ponto de restauração, reinício com retomada |
| `mcp.rs` | servidor MCP (JSON-RPC por stdio, escrito à mão) |
| `main.rs` | janela; argumentos `--retomar` e `--monitorar "instalador"` |
| `gui.rs` | estado, ações, navegação, diálogos, testes da janela |
| `gui/views.rs` | as telas (só desenham e chamam ações de `gui.rs`) |
| `gui/theme.rs` | cores claro/escuro, fontes do Windows, espaçamento, componentes |

Pasta de dados (quarentena e monitor): `%ProgramFiles%\LimpaTotal\dados` quando elevado
(com ACL só para administradores), senão `%LOCALAPPDATA%\LimpaTotal\dados`.

## Regras de segurança (invariantes)

Um erro aqui apaga dados de verdade.

1. Nada é apagado fora de `remove.rs`, e todo alvo passa por `protect.rs`: raízes do sistema e
   do perfil, junctions, pastas de outros programas, outros perfis e o próprio LimpaTotal são
   recusados. Caminho com menos de dois níveis (`D:\Algo`) também.
2. `uninstall_and_scan` lê a pasta de instalação **antes** de desinstalar. A varredura só roda se
   `Outcome::allows_scan()`.
3. Quarentena entre discos: copia, confere tamanhos e só então apaga. Cópia que falha mantém a
   origem. O manifesto é gravado antes da ação.
4. Risco (`Residue::risk`): **Alto** = `keep` (categoria "Preservar": pasta com `.git`, ou pasta
   vizinha da instalação, fora dos locais padrão, com o nome do programa); **Baixo** = confiança
   alta e sem dados pessoais; o resto é **Médio**. **Só o baixo vem marcado.** Itens "Preservar"
   marcados geram aviso "ATENÇÃO" na confirmação (janela e MCP).
5. `App::protected` = `NoRemove=1` **e** `Publisher == "Microsoft Corporation"` (hoje, o Edge).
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
9. `work()` substitui `busy`: nenhum botão que dispare trabalho pode ficar clicável enquanto há
   outro em andamento (hoje: `add_enabled_ui` no painel central e o aviso modal `notice`).

## Interface

- Espaçamento em `theme.rs`: `EDGE` 16, `BLOCK` 12, `ITEM` 8. Painéis usam `theme::page`.
- Botão preenchido: `theme::primary` / `theme::danger`. No egui 0.38 o **foco usa o estilo
  `active`**; o contorno de foco fica ali.
- Aba ativa precisa de `frame_when_inactive(selected)`, senão o destaque não aparece.
- Controles personalizados precisam ser acessíveis (botões comuns; `CollapsingHeader` não expõe
  clique à automação).
- Segue o tema claro/escuro do sistema. Verifique os dois e a janela mínima (760×500).
- Ao abrir o painel de detalhes a tabela troca de colunas e de `id_salt`; por isso o clique
  direito não seleciona a linha (o menu fecharia).
- O log é o único lugar com o resultado das ações: fica no rodapé e abre sozinho em falha.

## Testar a janela

- Use o build de depuração. Navegação por UI Automation (nomes dos botões) e captura com
  `PrintWindow`; mensagens de janela postadas não chegam ao app. Para clique direito, um
  `raw_input_hook` temporário injeta o evento (remova antes de commitar).
- O usuário pode estar digitando: envie a janela para o fundo sem ativar, e não insista se a
  captura falhar.
- **Nunca acione "Remover", "Sim" numa desinstalação, reinício ou recursos do Windows** para
  testar. Seguros: "Ver resíduos (sem remover)", navegar, abrir diálogo e responder "Não".
- Capturas mostram os programas instalados do usuário: só na pasta temporária da sessão.
- MCP em somente leitura (`list_apps`, `scan_leftovers`) serve para conferir o núcleo em dados
  reais.

## Nunca verificado de ponta a ponta

Desinstalação real (clássica, MSI, Store) e remoção real pela janela; ponto de restauração;
reiniciar e retomar; restaurar serviço ou tarefa; monitorar um `.msi` real; seletor de arquivo;
UAC a partir do Explorer; ativar/desativar recurso do Windows; teclas Enter/Esc físicas no
diálogo (só teste unitário); redirecionamento para os bloqueios quando a desinstalação falha.
Não diga que funcionam sem testar.

## Pendências conhecidas

- A varredura não cobre CLSID/COM, associações de arquivo, protocolos, regras de firewall nem
  variáveis de ambiente. Exemplo real (Unsloth): `HKCU\SOFTWARE\Unsloth AI`,
  `HKCU\SOFTWARE\Classes\unsloth` e `TORCHINDUCTOR_CACHE_DIR` ficam para trás. Foi oferecido
  cobrir; o usuário ainda não respondeu.
- Tamanho medido pode contar pasta aninhada duas vezes (suspeita: Battle.net e Diablo IV, não
  confirmada). Por isso não há total de espaço na lista.
- Pastas com o nome do programa soltas na raiz de um disco não são listadas.
- Só o `HKCU`/perfil da conta que elevou é visto. Programas portáteis não aparecem.
- "Todos os rastros" não é garantido; ver "Limites" no `README.md`.
