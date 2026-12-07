# RemoteDesk

Acesso remoto seguro e simples para **Windows** e **Android**.

- Windows → Windows: um computador acessa e controla outro (cada um pode ser Host e Client).
- Android → Windows: tablets e smartphones acessam computadores.

> ⚠️ **Projeto em desenvolvimento — ainda não use como solução de produção.**
> **Estado atual: versão 0.3.0 (Etapa 3 — Cliente Windows, em validação).**
> Este computador já pode ser acessado (tela, mouse e teclado) mediante
> pareamento e aprovação. O visualizador gráfico funciona, mas ainda não foi
> validado entre dois computadores; transferência de arquivos e o app Android
> chegam nas próximas etapas. Veja [docs/plano.md](docs/plano.md).

## Baixar

**[⬇ Baixar a versão prévia (Releases)](https://github.com/eesquio/RemoteDesk/releases)** · [Como instalar e usar](docs/instalacao.md)

## Estrutura

| Pasta | Conteúdo |
|---|---|
| `core/rd-protocol` | Mensagens e enquadramento do protocolo |
| `core/rd-identity` | Identidade do dispositivo (Ed25519 + certificado), proteção da chave (DPAPI) |
| `core/rd-auth` | Pareamento SPAKE2, códigos temporários, limitação de tentativas |
| `core/rd-storage` | Banco local SQLite (dispositivos, computadores, registros, configurações) |
| `core/rd-transport` | QUIC + TLS 1.3 mútuo com identidade fixada |
| `core/rd-session` | Host e Client: pareamento, autorização, aprovação, sessões, vídeo e entrada |
| `core/rd-capture` | Monitores e captura de tela (DXGI) |
| `core/rd-codec` | H.264 via Media Foundation (hardware ou software) |
| `core/rd-input` | Mouse e teclado (SendInput) |
| `core/rd-host-windows` | Pipeline do Host no Windows |
| `core/rd-discovery` | Descoberta na rede local (mDNS) |
| `core/rd-viewer` | Decodificação e imagem do visualizador |
| `core/rd-ffi` | API do núcleo para o app Flutter |
| `apps/remotedesk` | Aplicativo Flutter (Windows e Android) |
| `tools/rd-cli` | `remotedesk-cli`, ferramenta de teste do núcleo |
| `docs/` | Arquitetura, segurança, protocolo, requisitos, testes |

## Compilar e testar

Pré-requisitos e passos detalhados: [docs/desenvolvimento.md](docs/desenvolvimento.md).

```powershell
cargo test --workspace            # testes do núcleo Rust
cd apps/remotedesk; flutter test  # testes da interface
```

## Testar o pareamento com a CLI (dois computadores na mesma rede)

No computador que será acessado (Host):

```powershell
remotedesk-cli --name "PC do Pai" host --pair
```

No outro computador (Client), usando o IP do Host e o código exibido:

```powershell
remotedesk-cli --name "Meu PC" pair 192.168.0.10 1234-5678
remotedesk-cli connect "PC do Pai"
```

O Host pergunta se deseja permitir o acesso (`s`/`n`).
Na primeira execução do Host, o Windows pode pedir permissão no Firewall:
permita somente em **redes privadas**.

## Documentação

- [Plano de desenvolvimento](docs/plano.md)
- [Arquitetura](docs/arquitetura.md)
- [Segurança](docs/seguranca.md)
- [Protocolo](docs/protocolo.md)
- [Requisitos mínimos](docs/requisitos.md)
- [Testes](docs/testes.md)
- [Histórico de versões](CHANGELOG.md)

## Licença

Distribuído sob a [licença MIT](LICENSE). Componentes de terceiros mantêm as
próprias licenças (por exemplo, `apps/remotedesk/rust_builder/cargokit/LICENSE`).
