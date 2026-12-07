# Changelog

Todas as mudanças relevantes do RemoteDesk. Formato baseado em
[Keep a Changelog](https://keepachangelog.com/pt-BR/1.1.0/); versões seguem
[Versionamento Semântico](https://semver.org/lang/pt-BR/).

## [0.3.0] — 2026-12-06 (prévia)

Etapa 3 — Cliente Windows. Primeira prévia para download. Visualizador validado
neste PC; **ainda não testado pela interface entre dois computadores**.

### Adicionado
- Descoberta de computadores na rede local (mDNS), somente em redes privadas.
- "Adicionar computador" pelo app (endereço + código de pareamento) e remoção.
- Visualizador: tela remota, mouse, teclado por posição física, troca de
  monitor, atalhos, ajuste à janela e tela cheia.

### Alterado
- Versão do protocolo: 2 → 3 (versões 0.2.x e 0.3.0 não se conectam).

### Corrigido
- Com **HDR** ligado a tela transmitida saía estourada (muito clara). A captura
  agora usa 16 bits e converte com o nível de branco SDR do monitor.

### Distribuição
- Instalador (Inno Setup, por usuário), versão portátil e APK, gerados por
  `scripts/build-release.ps1`, com licenças de terceiros incluídas.
- O APK ainda não funciona no Android (Etapa 4).

## [0.2.1] — 2026-11-18

### Segurança
- O Host passa a **recusar conexões de endereços públicos** (internet). São
  aceitos apenas rede local (10/8, 172.16/12, 192.168/16, link-local),
  Tailscale (100.64/10, fd7a::/16) e loopback. Encontrado no teste entre
  dois PCs: um deles tinha um IP público em uma placa de rede (VPN).
- O app lista somente endereços privados em "Endereços deste computador".

### Corrigido
- Texto do diálogo "Adicionar dispositivo" citava a opção "Adicionar
  computador", que ainda não existe no app.
- `remotedesk-cli connect --video`: a duração não era respeitada com a tela
  parada (15 s viraram 51 s); agora também mostra o codificador do Host.

## [0.2.0] — 2026-11-17

Etapa 2 — Host Windows.

### Adicionado
- `rd-capture`: detecção de monitores reais (nome amigável, posição no
  desktop virtual inclusive negativa, resolução, rotação, escala) e captura
  por DXGI Desktop Duplication no adaptador que controla cada monitor
  (funciona em notebooks com GPU híbrida). Conversão BGRA → NV12 (BT.709).
- `rd-codec`: H.264 via Media Foundation. Testa os codificadores de hardware
  registrados (NVENC, Quick Sync, AMF) com um teste real de codificação e usa
  o codificador por software do Windows como alternativa. Decodificador H.264
  de baixa latência (para o visualizador e os testes).
- `rd-input`: mouse (movimento absoluto multi-monitor, botões, rolagem) e
  teclado (teclas virtuais e texto Unicode) via `SendInput`. Teclas e botões
  pressionados são soltos ao fim da sessão.
- `rd-host-windows`: pipeline captura → conversão → codificação por monitor,
  com limite de FPS, quadro-chave sob demanda, pausa quando a tela não muda,
  descarte de quadros antes de codificar quando a rede não acompanha e
  recuperação após perda de acesso à tela.
- Protocolo v2: lista de monitores, início/fim de vídeo, quadro-chave sob
  demanda, fluxos QUIC unidirecionais para vídeo e entrada, avisos ao cliente.
  O Host exige `view_screen` para vídeo e `control_input` para entrada.
- App Windows: chave "Acesso remoto" (lembrada entre execuções), endereços
  deste computador, "Adicionar dispositivo" com código e contagem regressiva,
  diálogo "Solicitação de acesso remoto" (Permitir/Recusar, expira em 30 s),
  faixa "Sessão remota ativa" com botão Encerrar e alerta na barra de tarefas.
- CLI: `monitors`, `bench` (FPS, taxa, CPU) e `connect --video/--decode/
  --save/--input-test`.

### Alterado
- Versão do protocolo: 1 → 2 (dispositivos 0.1.0 e 0.2.0 não se conectam).
- Revogar pelo app encerra imediatamente as sessões do dispositivo.

### Limitações conhecidas
- Visualizador gráfico (acessar outro computador pelo app) chega na 0.3.0.
- Um monitor só pode ser transmitido para uma sessão por vez.
- Monitores girados (retrato) são transmitidos sem rotação; mudança de
  resolução durante a transmissão exige reabri-la (Etapa 5).
- Ponteiro do mouse não é desenhado no vídeo; a posição é enviada à parte
  para o visualizador desenhar (Etapa 3).
- Tela de login, UAC e janelas de administrador não são controláveis.

## [0.1.0] — 2026-11-17

Etapa 1 — Fundação.

### Adicionado
- Workspace Rust modular (`rd-protocol`, `rd-identity`, `rd-auth`,
  `rd-storage`, `rd-transport`, `rd-session`, `rd-ffi`).
- Identidade persistente por dispositivo: chave Ed25519 + certificado
  autoassinado; ID derivado do SHA-256 do certificado (independente de IP).
- Chave privada protegida pela DPAPI do Windows (nunca em texto puro).
- Transporte QUIC com TLS 1.3 e autenticação mútua obrigatória; o cliente fixa
  a identidade do Host; conexões anônimas são recusadas.
- Pareamento por código temporário de 8 dígitos (5 min, uso único, 5
  tentativas) com SPAKE2 e confirmação de chave vinculada às identidades TLS
  (proteção contra interceptação).
- Autorização individual por dispositivo com permissões (visualizar,
  controlar, enviar e receber arquivos) verificadas pelo Host.
- Acesso supervisionado com aprovação manual e expiração (30 s); acesso não
  supervisionado por dispositivo, desativado por padrão.
- Revogação imediata (encerra sessões ativas) e reverificação da autorização
  durante a sessão.
- Limitação de tentativas por IP (5 falhas em 10 min → bloqueio de 5 min).
- Prevenção de sessões duplicadas do mesmo dispositivo.
- Banco local SQLite com dispositivos autorizados, computadores conhecidos,
  histórico de endereços, registro de eventos (sem segredos) e configurações.
- Ferramenta `remotedesk-cli` para parear, conectar, listar, revogar e
  configurar permissões.
- Aplicativo Flutter (Windows/Android) com tema escuro azul: "Meu Computador",
  "Meus Computadores" e "Dispositivos Autorizados" com revogação.
- Documentação de arquitetura, segurança, protocolo, requisitos e testes.

### Limitações conhecidas
- Ainda não há captura/transmissão de tela, controle remoto, arquivos ou
  descoberta automática (Etapas 2 a 6).
- No Android, a proteção de chaves pelo Keystore ainda não foi implementada; o
  app mostra uma mensagem e não cria chaves sem proteção (Etapa 4).
- O Host escuta apenas em IPv4.
