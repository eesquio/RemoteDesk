# Segurança

O RemoteDesk controla computadores. Estas são as garantias implementadas na
versão 0.1.0 e como são verificadas.

## Identidade dos dispositivos
- Cada instalação gera um par de chaves **Ed25519** e um certificado X.509
  autoassinado (`rcgen`).
- O **ID do dispositivo** é derivado do SHA-256 do certificado. Não depende de
  nome, IP ou rede.
- A chave privada é gravada **somente protegida pela DPAPI** do Windows
  (escopo do usuário, com entropia adicional). Copiar o arquivo para outra
  conta ou computador não permite usá-la.
- No Android, a proteção será feita pelo **Android Keystore** (Etapa 4). Até
  lá, o app não cria chaves sem proteção.

## Canal criptografado
- **QUIC + TLS 1.3** (bibliotecas `quinn` e `rustls` com provedor `ring`).
  Nenhuma criptografia própria.
- **Autenticação mútua obrigatória**: o Host exige certificado do cliente e a
  prova de posse da chave (assinatura do handshake). Conexões anônimas são
  recusadas no handshake (teste `client_without_certificate_is_refused`).
- O cliente **fixa a identidade do Host** salva no pareamento. Outro
  computador no mesmo endereço é detectado (teste `impostor_host_is_detected`).
- ALPN `remotedesk/1` obrigatório; TLS 1.2 desativado.

## Pareamento
- O Host gera um **código de 8 dígitos**: válido por 5 minutos, de uso único e
  com no máximo 5 tentativas.
- O código **não trafega pela rede**: os dois lados executam **SPAKE2**
  (RFC 9382) usando o código como senha e as impressões digitais TLS como
  identidades, seguido de **confirmação de chave HMAC-SHA256**.
- Um intermediário apresentaria certificados diferentes a cada lado, e as chaves
  não confeririam (teste `man_in_the_middle_fails_even_with_right_code`).
- O QR Code (Etapa 4) conterá endereço, impressão digital do Host e o código
  temporário. Nunca senhas permanentes ou chaves.

## Autorização
- A descoberta e a conectividade de rede **não concedem acesso**.
- Cada dispositivo pareado tem permissões individuais: visualizar tela,
  controlar, enviar arquivos e receber arquivos. O **Host** calcula as
  permissões efetivas (pedido ∩ autorizado).
- **Acesso supervisionado** (padrão): o usuário do Host aprova cada conexão;
  sem resposta em 30 s, o pedido expira.
- **Acesso não supervisionado**: desativado por padrão, ativado por
  dispositivo e com confirmação explícita.
- **Revogação**: remove a autorização e encerra imediatamente as sessões
  ativas. Revogações feitas por outro processo (ex.: CLI) são detectadas na
  próxima verificação durante a sessão.
- Reconexão do mesmo dispositivo substitui a sessão anterior (sem duplicação).

## Tela e controle (0.2.0)
- O compartilhamento só ocorre com o **Acesso remoto ativado** pelo usuário no
  app e para sessões **aprovadas** (ou dispositivos com acesso não
  supervisionado explicitamente ativado).
- Vídeo exige a permissão "Visualizar tela"; mouse/teclado exigem
  "Controlar mouse e teclado". A verificação é feita no Host.
- Enquanto houver sessão, o app mostra a faixa **"Sessão remota ativa"** com
  botão **Encerrar**, e pisca na barra de tarefas ao iniciar.
- Entrada usa `SendInput` (API oficial). Ctrl+Alt+Del, tela de bloqueio, UAC
  e janelas de administrador continuam protegidos pelo Windows.
- Eventos inválidos (código de tecla fora da faixa, coordenadas inválidas,
  texto acima de 1024 caracteres) são descartados.

## Proteção contra tentativas
- 5 falhas (código errado, dispositivo desconhecido, pareamento sem janela
  aberta) em 10 minutos bloqueiam o IP por 5 minutos. Conexões de IP bloqueado
  são recusadas antes do handshake.

## Rede
- Nenhuma porta é aberta no roteador (sem UPnP). O RemoteDesk funciona na rede
  local ou em redes privadas como o Tailscale.
- Porta padrão: **UDP 47820**. O Windows Firewall pode pedir permissão: libere
  somente para redes privadas.

## Registros
- `event_log` registra pareamentos, conexões, recusas, revogações e bloqueios,
  **sem segredos** (nada de códigos ou chaves). Mantém as últimas ~5000
  entradas.

## Limites conhecidos (v1)
- Tela de login, UAC e área de trabalho segura não ficam acessíveis (o Host
  roda na sessão do usuário).
- Janelas executadas como administrador não recebem entrada se o RemoteDesk não
  estiver elevado (proteção UIPI do Windows, que não será contornada).
