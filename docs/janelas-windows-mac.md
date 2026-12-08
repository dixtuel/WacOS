# Janelas do Windows que ainda aparecem com cara de Windows

Inventário de 05/12/2026 para a versão normal do WacOS (Rust, branch `claude/rust-port-teste-23da8b`), com o
Explorador rodando no fundo (`explorer=fundo`). Para cada janela: quem abre, se dá para trocar pelo visual do Mac com
segurança e como. Toda troca fica atrás de um ajuste no `ajustes.txt`, **desligado por padrão**, e nunca no tema
Leopard (que tem desenho próprio). A versão nativa em teste (branch `claude/mac-base-sem-explorer`, C++) já trocou
algumas; o que foi reaproveitado de lá está indicado.

## Regra comum: a original continua viva

Todas as trocas seguem o mesmo molde dos alertas (`alertas.rs`) e do Abrir/Salvar (`dialogs.rs`):

1. Um `SetWinEventHook(EVENT_OBJECT_SHOW)` fora do processo vê a janela do Windows aparecer. Ela é reconhecida pelos
   **ids dos controles** (não pelo título, que muda com o idioma).
2. A original sai da tela (`-32000`), **sem fechar**, e guarda o lugar dela nas propriedades `ShellAlertaX/Y` (um Shell
   que cair devolve a janela à tela quando abrir de novo).
3. O painel do Mac responde **na própria original** (texto no campo dela, clique no botão dela). Quem executa a ação
   é o Windows: nada de reimplementar o que ele já faz.
4. Nada que possa demorar roda na thread da interface: falar com a original (`SendMessageTimeout`), ler pastas e
   ícones, diálogos modais. Se a original não responder, ela volta para a tela.
5. Programa elevado (administrador) não deixa mexer na janela dele: fica a do Windows.

## Inventário

| Janela | Quem abre | Troca? | Como | Ajuste | Estado |
|---|---|---|---|---|---|
| **Executar** (Win+R, "Type the name of a program…") | Explorer; `RunFileDlg` de qualquer programa | Sim | Painel do Mac (Sequoia/Tahoe/Golden Gate) com o campo, histórico do Windows (RunMRU), pastas e arquivos do caminho digitado (com `%VARIÁVEIS%` e `~`), Procurar…, Ctrl+Shift+Enter como administrador. O texto vai para a original, que roda. Não captura o Win+R. | `executar_mac=1` | **Feito** (`executar.rs`, Rust 5350060) |
| **Substituir ou Ignorar** (conflito ao copiar/mover no Explorador) | janela de progresso do Explorer (DirectUI) | Sim | Alerta do Mac de três botões (Substituir, Ignorar, Parar); a resposta aperta o botão do bloco pela UI Automation. Porte de 363c1c8 (nativo). Se a resposta não pegar em 3 s, a do Windows volta. | `conflito_mac=1` | **Feito** (`progresso.rs`, Rust f478d79) |
| **Desligar o Windows** (Alt+F4 na área de trabalho) | Explorer (`Shut Down Windows`) | Sim | Alerta do Mac "Tem certeza de que deseja desligar o computador agora?" com Desligar, Reiniciar e Cancelar; a original recebe Cancelar e o Shell desliga/reinicia como o menu da Apple. | `desligar_mac=1` | **Feito** (`desligar.rs`, Rust 70d1c7d) |
| **Propriedades** de arquivo, pasta, unidade e atalho | Explorer, apps (`SHObjectProperties`, verbo `properties`, Alt+Enter) | Sim, com limite | Abre o **Obter Informações** do Finder do item (título "Informações de x" com o ícone, "Onde" com ▸, Bloqueado e Oculto, prévia, seções que abrem e fecham); a folha do Windows fecha. Unidade: pelo "Unidade C:" da pizza, com Formato, Capacidade, Disponível e Usado. Atalho: a aba Geral é pedida (PSM_SETCURSEL) e o Obter Informações mostra o "Original". Vários itens, impressoras, rede: fica a do Windows. | `propriedades_mac=1` | **Feito** (`propriedades.rs` + Finder `info.rs`, Rust dd3b5bd, abdfea2, 7a4a925) |
| **Cor** (`ChooseColor`) | programas Win32 (Paint antigo, editores) | Sim | Painel de Cores do Mac; a escolha é escrita nos campos R/G/B da original e ela recebe OK. Porte de a35bd0b (nativo, testado na VM). | `cores_mac=1` | **Feito** (`paineis.rs`, Rust 49c4427) |
| **Fonte** (`ChooseFont`) | WordPad antigo, Bloco de Notas antigo, apps Win32 | Sim | Painel de Fontes do Mac; família, estilo e tamanho escritos nos combos da original. Porte de a35bd0b. | `fontes_mac=1` | **Feito** (`paineis.rs`, Rust 49c4427) |
| **Imprimir** (diálogo Win32 com abas) | apps Win32 (`PrintDlgEx`) | Sim, com risco | Painel de Imprimir do Mac lendo impressoras, cópias e páginas da original e respondendo pela UI Automation. Porte de 37d5cc9 (nativo, testado só com o Microsoft Print to PDF). O Imprimir **moderno** do Windows 11 (apps da Loja, Bloco de Notas novo) é XAML de outro processo e não dá. | `imprimir_mac=1` | Não feito nesta rodada: é a troca mais arriscada (responde pela UI Automation numa janela que manda papel para a impressora; a nativa só testou com o Microsoft Print to PDF). Precisa de teste com impressora de verdade antes. |
| **Menu Win+X** ("Quick Link": Gerenciador de Dispositivos, Terminal, Desligar…) | Explorer | Sim | Menu de vidro do Mac abaixo da Apple com os mesmos itens; os nossos onde existem (Monitor de Atividade, Ajustes, Finder, Spotlight, Executar do Mac). Só com o gancho completo do teclado. | `winx_mac=1` | **Feito** (`winx.rs`, Rust dc94b14, eb6bb22) |
| **Projetar** (Win+P) | Windows (XAML) | Sim | Menu do Mac no canto da Central de Controle (Somente a Tela do PC, Duplicar, Estender, Somente a Segunda Tela), com o visto no modo atual; aplica pelo `SetDisplayConfig`. | `projetar_mac=1` | **Feito** (`projetar.rs`, Rust 50278b1, 5f3c354) |
| **Gerenciador de Tarefas** (Ctrl+Shift+Esc) | Windows | Já | O gancho do teclado já abre o nosso Monitor de Atividade (e Ctrl+Alt+Esc o Forçar Encerrar). | — | Já existia |
| **Executar como administrador** | Executar | Já | Ctrl+Shift+Enter no painel da Executar do Mac. | `executar_mac` | Feito com a Executar |
| **Seletor de emoji** (Win+.) | Windows (XAML, `TextInputHost`) | Não agora | Seria o Visualizador de Caracteres do Mac: um app inteiro (busca, categorias, inserir no campo do outro programa). Fica como pedido separado. | — | Não feito |
| **Mixer de volume** | Configurações > Som | Já | O menu de Som do WacOS já tem o volume por app; a página do Windows vira o nosso Ajustes com `ajustes_no_lugar_windows` (outra sessão). | — | Já existia |
| **Conectar a Wi-Fi** | barra do Windows (XAML) | Já | A Central de Controle do WacOS tem a lista de redes; a janela do Windows só aparece pela bandeja dele, que fica escondida. | — | Já existia |
| **"Este app quer fazer alterações"** fora da tela segura | `consent.exe` | Não | Mesmo com a tela segura desligada, desenhar por cima do UAC abriria espaço para clicar "Sim" por engano (ou por outro programa). Nunca trocar. | — | Não trocar |
| **Painel de Controle** (applets) | Windows | Não | Apps inteiros, não diálogos. O Configurações vai para o nosso Ajustes (`ajustes_no_lugar_windows`, outra sessão). | — | Fora do escopo |
| **Procurar Pasta** (`SHBrowseForFolder`) | instaladores, apps antigos | Já | O Finder em modo escolher pasta, quando a janela tem o campo de texto (0x3744). Sem o campo, fica a do Windows (não há onde escrever a escolha). | `dialogos_mac` | Já existia (`dialogs.rs`) |
| **Abrir / Salvar** | todos os programas | Já | Finder (DialogoMac.dll e `dialogs.rs`) | — | Já existia |
| **Caixas de mensagem** (MessageBox, TaskDialog simples) | todos os programas | Já | Alerta do Mac | `alertas_mac` | Já existia |
| **Renomear com extensão** ("If you change a file name extension…") | Explorer | Já | É uma caixa de mensagem Sim/Não: o alerta do Mac já pega | `alertas_mac` | Já existia |
| **Excluir / grande demais para a Lixeira / Lixeira cheia** | Explorer | Já | `is_delete_dialog` em `alertas.rs` | `alertas_mac` | Já existia |
| **Progresso de cópia** | Explorer | Já | `progresso.rs` | `progresso_mac` | Já existia |
| **Escolher Ícone** ("Change Icon", `PickIconDlg`) | Propriedades de atalho, pastas | Dá, mas raro | Grade de ícones do Mac lendo o arquivo do campo (ExtractIconEx numa thread) e escolhendo na ListBox da original (LB_SETCURSEL + OK). Só aparece dentro de outra folha do Windows (Propriedades de atalho), então só vale depois das Propriedades. | `icone_mac=1` | Fica para depois |
| **Abrir com** (Windows 11, `OpenWith.exe` XAML) | Explorer, apps | Não com segurança | A nativa tentou (d227e39, 608d3d2) e voltou atrás (01bd413): a janela XAML se fecha ao perder o foco e a lista lida pela UI Automation veio vazia a partir da segunda vez, deixando a original presa invisível. O Finder do WacOS já tem o próprio "Abrir Com". | — | Não trocar |
| **Senha de rede / credenciais** (`CredUI`, "Windows Security") | acesso a pastas de rede, apps | Não | Pede senha: o WacOS não deve ler nem repassar credenciais. | — | Não trocar |
| **UAC** ("Do you want to allow this app…") | Windows | Não | Roda na área de trabalho segura (`Winlogon`), fora do alcance de qualquer programa. | — | Impossível |
| **Ctrl+Alt+Del, logon, tela segura** | Windows | Não (por aqui) | É a tela segura. A troca existe só como o projeto à parte AuthUX (testado na VM), fora do pacote. | — | Impossível aqui |
| **Aviso de bateria fraca, "Remover hardware com segurança", atualização** | Windows | Não é janela | São notificações do sistema (toasts). Seguem o caminho das notificações; não há diálogo para trocar. | — | Fora do escopo |
| **Formatar disco** (`SHFormatDrive`) | Explorer | Não | Ação destrutiva e rara: trocar o desenho de uma janela que apaga um disco não compensa o risco de responder errado nela. | — | Não trocar |
| **Opções de Pasta, Mapear Unidade de Rede, Propriedades de unidade** | Explorer | Não agora | Folhas com várias abas e muitos controles; sem equivalente direto no Mac (as opções do Finder já existem no próprio Finder do WacOS). | — | Não trocar |
| **Gerenciador de Tarefas, Painel de Controle, Configurações** | Windows | Não são diálogos | Apps inteiros. O WacOS tem o Monitor de Atividade e os Ajustes próprios. | — | Fora do escopo |

## Como reconhecer cada uma (ids estáveis, sem depender do idioma)

- **Executar**: `#32770` com ComboBox id 12298 (0x300A, o Edit dentro dele é 1001), botões 1 (OK), 2 (Cancelar) e
  12288 (0x3000, Procurar…); Static 12305 ("&Open:"), 12289 (a explicação) e 12297 (ícone). Conferido em 05/12 abrindo
  a `RunFileDlg` pelo `rundll32 shell32.dll,#61` (WMI) e lendo os filhos.
- **Desligar o Windows**: `#32770` sem dono, ComboBox 2001 (a ação), Static 2028 ("What do you want the computer to
  do?"), Static 2002 (a explicação), botões 1, 2 e 9 (Ajuda); ComboBox 2003 e botão 2010 escondidos (rastreador de
  desligamento). Conferido em 05/12 abrindo pelo `Shell.Application.ShutdownWindows()` e cancelando.
- **Substituir ou Ignorar**: blocos `IdTileKeepSource` / `IdTileKeepDest` / `IdTileDecideForEach` na janela de
  progresso (UI Automation), como a nativa leu na VM.
- **Propriedades**: `#32770` de primeiro nível com `SysTabControl32` e título de propriedades ("x Properties"); aba
  Geral com o nome no Edit mais alto e o valor ao lado de "Location:". Conferido em 05/12 abrindo as propriedades de um
  arquivo pelo `Shell.Application` (InvokeVerb "properties") e fechando.
- **Cor** (`ChooseColor`): Edits 703..708 (matiz, sat., lum., vermelho, verde, azul) e botão 719. **Fonte**
  (`ChooseFont`): ComboBox 1136, 1137 e 1138. Conferidos em 05/12 com o ColorDialog e o FontDialog do WinForms.

## Ajustes

Todos no `%APPDATA%\Shell\ajustes.txt`, lidos a cada janela (ligar e desligar não pede reiniciar o Shell):

```
executar_mac=1      Executar (Win+R) do Mac
desligar_mac=1      Desligar (Alt+F4 na área de trabalho) no alerta do Mac
conflito_mac=1      Substituir ou Ignorar no alerta do Mac
propriedades_mac=1  Propriedades -> Obter Informações do Finder
winx_mac=1          Win+X -> menu do Mac
projetar_mac=1      Win+P -> menu do Mac (projetar)
cores_mac=1         Cor -> Painel de Cores do Mac
fontes_mac=1        Fonte -> Painel de Fontes do Mac
```

Um só gancho (`EVENT_OBJECT_SHOW`, em `executar.rs`) olha as `#32770` novas quando algum desses ajustes está ligado e
entrega cada uma ao seu módulo. Os ajustes ainda não aparecem no app Ajustes (outra sessão está mexendo nele):
por enquanto, só pelo `ajustes.txt`.

## Conferência

Sem SendInput e sem computer-use: os painéis são conferidos pelo modo foto do Shell
(`WacOSShell.exe --foto=<png> --tema=sequoia|tahoe|golden [--escuro] --painel=executar[:<texto>]`), pelos testes
(`cargo test -p wacos-shell -- executar propriedades paineis`) e pelos logs (`executar:`, `desligar:`, `progresso: conflito`, `propriedades:`, `cores:`, `fontes:` no shell.log).
Fotos: `--painel=executar[:<texto>]`, `--painel=winx[:desligar]`, `--painel=projetar`, `--painel=alerta:desligar`, `--painel=alerta:conflito`, `--painel=cores`,
`--painel=fontes`. No modo foto os símbolos SF (o computador do alerta, o relógio do histórico) não aparecem, nem nos
alertas que já existiam; ao vivo eles vêm de `icones\simbolos` da instalação.

**Não testado ao vivo** (nada foi instalado no PC): o caminho completo de cada troca com o Shell rodando. O que foi
conferido ao vivo é a estrutura de cada janela do Windows (ids) e, pelos testes, a lógica sem janela (histórico,
caminhos, `%VARIÁVEIS%`, cores, nomes de propriedades). A estrutura das janelas do Windows foi
lida abrindo-as pelo WMI/COM e fechando com Cancelar.

## Conferido ao vivo no PC (05/12, rust-5f3c354 instalado)

- Executar (`executar_mac=1`): a Executar aberta pelo `rundll32 shell32.dll,#61` (WMI) vira o painel, com o foco; Esc
  cancela a original. Mais opaca e sem piscar desde b7139ed (o usuário aprovou: "está mais bonito do que antes").
- Win+X e Win+P (`winx_mac=1`, `projetar_mac=1`): abertos pela mesma mensagem que o gancho manda (WM_APP+40), o menu
  aparece na frente com os itens certos e o Esc fecha. Com um monitor, só "Somente a Tela do PC" fica ativo.
- Desligar, Substituir ou Ignorar, Propriedades, Cor e Fonte continuam desligados no PC (só fotos e ids conferidos).

## O que ainda falta (05/12, terceira rodada)

Conferido no PC: ligados hoje `executar_mac`, `winx_mac`, `projetar_mac` e `propriedades_mac`; prontos mas
desligados `desligar_mac`, `conflito_mac`, `cores_mac`, `fontes_mac` e o Win+V do WacOS (`historico_copiar`). Já
cobertos e ligados por padrão: Abrir/Salvar (Finder), caixas de mensagem (alertas), progresso de cópia, notificações
(banners do Mac; o toast do Windows sai da tela), volume (HUD do Mac), Ctrl+Shift+Esc (Monitor de Atividade).

Em ordem de prioridade (o que mais aparece no dia a dia primeiro):

| # | Janela do Windows | No Mac vira | Tamanho | Dá? |
|---|---|---|---|---|
| 1 | Desligar, Substituir ou Ignorar, Cor, Fonte, Win+V | (já feitos) | pequeno | Sim: só ligar os ajustes no PC (pedir ao usuário) |
| 2 | Interrupções da cópia: "arquivo em uso", "caminho muito longo", "precisa de permissão", "mesclar pasta" (blocos da janela de progresso com Tentar de Novo/Ignorar/Cancelar) | alerta do Mac do Finder ("O item x está em uso…", "Você precisa de permissão…") com os mesmos botões | médio | Sim, no mesmo caminho do conflito (`progresso.rs`, UI Automation) |
| 3 | WER: "x parou de funcionar" / "x não está respondendo" (WerFault, TaskDialog) | "O x fechou inesperadamente" com Reabrir / Relatar…; e "não está respondendo" → Forçar Encerrar | médio | Sim, como os alertas (a resposta vai para o botão do TaskDialog) |
| 4 | Win+Shift+S (Ferramenta de Captura) | o nosso Captura de Tela (⇧⌘5) | pequeno | Sim: hoje o Shell abre o `ms-screenclip:`; um ajuste manda para o WacOSScreenshot |
| 5 | Senha do Wi-Fi (a Central do WacOS abre o painel de redes do Windows para redes com senha) | a folha do Mac "A rede x requer uma senha WPA2" na própria Central | médio | Sim (WlanConnect com perfil); a senha é digitada pelo usuário no nosso campo |
| 6 | "Abrir com" / "Escolher um app" (Windows 11, OpenWith.exe XAML) | "Abrir Com" do Finder / "Escolher Aplicativo" | médio | Em parte: "só desta vez" sim (abrir no app escolhido); "sempre" não, o Windows 11 protege o app padrão (UserChoice) |
| 7 | Win+. (emoji) | Visualizador de Caracteres | grande | Sim, mas é um painel inteiro e precisa colar no app da frente |
| 8 | Imprimir clássico (PrintDlgEx) | painel Imprimir do Mac | grande | Com risco (porte do nativo 37d5cc9, só testado com Microsoft Print to PDF); o Imprimir moderno (XAML) não |
| 9 | Procurar Pasta antiga, só com a árvore (sem campo de texto) | o Finder escolhendo pasta | médio | Difícil: sem campo, não há onde escrever a escolha na janela de outro processo |
| 10 | Gerenciador de Tarefas aberto por outros caminhos (tela do Ctrl+Alt+Del, atalho direto) | Monitor de Atividade | pequeno | Só pelo registro do Windows (IFEO, administrador): pedir antes |
| — | UAC, senhas e credenciais (CredUI), SmartScreen ("O Windows protegeu o computador") | — | — | Não: tela segura ou aviso de segurança; trocar o desenho abriria espaço para enganar o usuário |
| — | Gerenciador de Dispositivos, snap-ins do mmc, Painel de Controle | — | — | Não: apps inteiros (o Configurações já vai para o nosso Ajustes com `ajustes_no_lugar_windows`) |
| — | Bloco de Notas, Paint, Calculadora | TextEdit, Pré-Visualização, Calculadora do WacOS | — | Já existem; é questão de app padrão, não de janela |
| — | Emparelhar Bluetooth | — | — | O aviso vira banner do Mac; o PIN é do Configurações do Windows (XAML) |
