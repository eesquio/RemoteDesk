# Protocolo (versão 2)

Transporte: QUIC/TLS 1.3, ALPN `remotedesk/1`, porta UDP padrão 47820.
O cliente abre um fluxo bidirecional de **controle**. Cada mensagem é
`u32 little-endian (tamanho) + corpo postcard`, com no máximo 64 KiB.

## Abertura (todas as conexões)
```
Client → Hello { protocol_version, device_name, platform }
Host   → HelloAck { protocol_version, device_name, platform }
         ou Rejected { UnsupportedVersion | ProtocolError }
```

## Pareamento
```
Client → PairStart { spake_msg = SPAKE2_A(código, id_A=fp_cliente, id_B=fp_host) }
Host   → PairChallenge { spake_msg = SPAKE2_B(...) }
         ou Rejected { PairingNotActive | PairingFailed }
Client → PairConfirm { mac = HMAC(K, "…confirm-client-v1" ‖ fp_cliente ‖ fp_host) }
Host   → PairResult  { mac = HMAC(K, "…confirm-host-v1"   ‖ fp_cliente ‖ fp_host) }
         ou Rejected { PairingFailed }
```
No sucesso, o Host salva o cliente em `authorized_devices` e o cliente salva o
Host em `known_hosts` (somente após verificar o MAC do Host).

## Sessão
```
Client → ConnectRequest { requested: Permissions }
Host   → Pending                       (se precisar de aprovação manual)
Host   → Accepted { session_id, granted }
         ou Rejected { UnknownDevice | NoPermission | DeniedByUser | ApprovalTimeout }
Client ↔ Ping { seq } / Pong { seq }   (o Host reverifica a autorização a cada Ping)
Client → Bye
```

## Códigos de encerramento (QUIC application close)
| Código | Significado |
|---|---|
| 0 | Normal |
| 1 | Acesso revogado |
| 2 | Substituída por nova conexão |
| 3 | Host desativado |
| 4 | Erro de protocolo |
| 5 | Conexão recusada |

## Sessão ativa (v2)
Canal de controle:
```
Client → ListMonitors                       Host → Monitors { [MonitorInfo] }
Client → StartVideo { monitor_id, settings } Host → VideoStarted { monitor_id, w, h, encoder }
Client → StopVideo { monitor_id }            Host → VideoStopped { monitor_id, reason }
Client → RequestKeyframe { monitor_id }      Host → SessionNotice { message }  (negado/erro)
```
`MonitorInfo`: id, nome, x, y (podem ser negativos), largura, altura,
principal, rotação, escala. `VideoSettings`: max_fps (1–60), bitrate_kbps
(300–50 000) — o Host aplica os limites.

Fluxos unidirecionais (primeiro quadro identifica o conteúdo, `StreamHello`):
- **Host → cliente, vídeo**: `StreamHello::Video { monitor_id, w, h }`, depois
  `VideoPacket { pts_us, keyframe, cursor, data (H.264 Annex B) }` (≤ 16 MiB).
  Todo quadro-chave carrega SPS/PPS.
- **Cliente → Host, entrada**: `StreamHello::Input`, depois `InputEvent`
  (≤ 8 KiB): `MouseMove { monitor_id, x, y }` (0–1 normalizado),
  `MouseButton`, `MouseWheel` (unidades de 120), `Key { vk, down }`,
  `Text { text }` (≤ 1024 caracteres), `ReleaseAll`.

Regras do Host: vídeo e lista de monitores exigem `view_screen`; entrada
exige `control_input` (sem a permissão, o fluxo é recusado e o cliente recebe
um aviso). Ao fim da sessão, teclas e botões pressionados são soltos.
