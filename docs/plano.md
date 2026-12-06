# Plano de desenvolvimento

| Etapa | Entrega | Versão | Estado |
|---|---|---|---|
| 1. Fundação | Identidade, chaves protegidas, QUIC/TLS mútuo, pareamento SPAKE2, permissões, revogação, limite de tentativas, CLI, app Flutter base | 0.1.0 | **Concluída** |
| 2. Host Windows | Captura DXGI por monitor, H.264 (Media Foundation), injeção de mouse/teclado, indicador de sessão ativa | 0.2.0 | **Concluída** (ver limitações no CHANGELOG) |
| 3. Cliente Windows | Descoberta mDNS, conexão pela interface, visualizador, controle, tela cheia | 0.3.0 | Em validação |
| 4. Cliente Android | Keystore, pareamento por QR, MediaCodec, gestos, modos Direto/Touchpad, teclado, S Pen | 0.4.0 | — |
| 5. Múltiplos monitores | Seleção, lado a lado, escala, coordenadas negativas, mudanças dinâmicas | 0.5.0 | — |
| 6. Arquivos | Envio/recebimento em blocos, SHA-256, cancelamento, pastas autorizadas | 0.6.0 | — |
| 7. Segurança e acesso externo | Não supervisionado na interface, reconexão, guia Tailscale | 0.7.0 | — |
| 8. Otimização | Perfis de qualidade, FPS adaptativo, textura GPU sem cópia, medições | 0.8.0 | — |
| 9. Distribuição | RemoteDesk-Setup.exe (Inno Setup), RemoteDesk.apk assinado | 0.9.0 → 1.0.0 | — |

A versão 1.0.0 só será declarada após validação em dispositivos físicos.

## Decisões técnicas (resumo)

- **Flutter + Rust**: uma interface para Windows e Android; núcleo de rede,
  criptografia e captura em Rust (ponte `flutter_rust_bridge`).
- **QUIC em vez de WebRTC**: o principal ganho do WebRTC é atravessar NAT, que
  não é necessário em rede local nem com Tailscale. QUIC (RFC 9000) já é
  criptografado (TLS 1.3) e multiplexa vídeo, controle e arquivos.
- **H.264 do sistema** (Media Foundation no Windows, MediaCodec no Android):
  aproveita NVENC/AMF/Quick Sync quando disponíveis, com codificador por
  software do próprio Windows como alternativa. Sem codec próprio e sem FFmpeg.
- **"Todos os monitores" = um fluxo por monitor**, montados lado a lado no
  cliente (evita imagens acima de 4096 px, limite comum de decodificadores
  Android).
- **Um único projeto Flutter** (`apps/remotedesk`) para Windows e Android.
