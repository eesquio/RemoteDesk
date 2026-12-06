# Arquitetura

```
┌───────────────────────────────────────────────┐
│ apps/remotedesk  (Flutter — Windows e Android) │
└───────────────────────┬───────────────────────┘
                        │ flutter_rust_bridge (core/rd-ffi)
┌───────────────────────┴───────────────────────┐
│ rd-session   Host / Client, autorização,       │
│              aprovação, sessões                │
├──────────────┬──────────────┬─────────────────┤
│ rd-auth      │ rd-storage   │ rd-transport    │
│ SPAKE2,      │ SQLite       │ QUIC + TLS 1.3  │
│ tentativas   │              │ mútuo           │
├──────────────┴──────────────┴─────────────────┤
│ rd-identity (Ed25519, certificado, DPAPI)      │
│ rd-protocol (mensagens, enquadramento)         │
└───────────────────────────────────────────────┘
Host Windows (implementa rd_session::services::HostServices):
  rd-host-windows ─┬─ rd-capture  (DXGI Desktop Duplication, monitores, BGRA→NV12)
                   ├─ rd-codec    (H.264 Media Foundation: hardware → software)
                   └─ rd-input    (SendInput: mouse e teclado)
Futuro: rd-discovery (mDNS), rd-files.
```

## Pipeline de vídeo (Host)

```
thread por monitor:  AcquireNextFrame ──► staging (CPU) ──► NV12 ──► H.264
                         │ sem mudança: nada é enviado          │
                         └ só o ponteiro mudou: quadro pequeno  ▼
sessão (tokio):      canal (4 quadros) ──► fluxo QUIC unidirecional ──► cliente
```
- Se o canal está cheio (rede lenta), o quadro é pulado **antes** de codificar,
  sem corromper o fluxo H.264.
- O cliente pode pedir quadro-chave (`RequestKeyframe`).
- O Windows permite uma duplicação por monitor e processo: uma segunda
  transmissão do mesmo monitor recebe "Este monitor já está sendo transmitido".

## Responsabilidades

| Módulo | Função |
|---|---|
| `rd-protocol` | Tipos de mensagem (`ClientMessage`, `HostMessage`), permissões, códigos de encerramento, enquadramento `u32 + postcard` com limite de tamanho |
| `rd-identity` | Gera/carrega a identidade; `SecretProtector` abstrai a proteção da chave (DPAPI no Windows; Keystore no Android na Etapa 4) |
| `rd-auth` | Código de pareamento, janela de pareamento (validade, tentativas), troca SPAKE2 + confirmação HMAC, `RateLimiter` por IP |
| `rd-storage` | `Database` (SQLite, WAL): `authorized_devices`, `known_hosts`, `host_addresses`, `event_log`, `settings` |
| `rd-transport` | Endpoints QUIC (quinn) com rustls/ring; verificadores por impressão digital |
| `rd-session` | `Host` (aceita conexões, aplica regras, emite `HostEvent`, encaminha vídeo/entrada respeitando permissões) e `Client` (`pair`, `connect`, `ClientSession` com monitores, vídeo e entrada). Interface `HostServices` para a plataforma |
| `rd-capture` | Monitores (DXGI + DisplayConfig) e captura DXGI Desktop Duplication |
| `rd-codec` | H.264 Media Foundation: codificador (hardware/software) e decodificador |
| `rd-input` | `SendInput` com mapeamento multi-monitor e liberação de teclas |
| `rd-host-windows` | `WindowsHostServices`: pipeline de vídeo e executor de entrada |
| `rd-ffi` (pacote `rust_lib_remotedesk`) | Funções expostas ao Dart; estado global do app. O nome do pacote precisa ser igual ao da biblioteca, pois o cargokit localiza o binário pelo nome do pacote |
| `tools/rd-cli` | Ferramenta de teste/diagnóstico usando os mesmos módulos |

## Dados locais

- Windows: `%LOCALAPPDATA%\RemoteDesk\` (compartilhado entre app e CLI)
  - `device.rdid` — certificado + chave privada protegida pela DPAPI
  - `remotedesk.db` — banco SQLite
- Android: pasta privada do aplicativo (`getApplicationSupportDirectory`).

## Fluxo de eventos do Host

O `Host` envia eventos por um canal (`HostEvent`): pedido de aprovação,
dispositivo pareado, sessão iniciada/encerrada, conexão recusada. A interface
(ou a CLI) responde às aprovações com `approve()`/`deny()`. Sem resposta dentro
do prazo, o pedido expira e o acesso é recusado.
