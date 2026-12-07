# Testes

Ambiente de desenvolvimento: Windows 11 Pro (26300), i9-14900HX, GPU híbrida
(RTX 4090 Laptop + Intel UHD), 2 monitores 2560×1440 (Gigabyte M32Q e M27Q),
Rust 1.100, Flutter 3.50.

## Automatizados — versão 0.2.0 (17/11/2026)

| Conjunto | Comando | Resultado |
|---|---|---|
| Núcleo Rust (unitários, ponta a ponta e hardware real) | `cargo test --workspace --no-fail-fast` | **75 aprovados**, 0 falhas, 1 ignorado* |
| Lint Rust | `cargo clippy --workspace --all-targets` | Sem avisos |
| Interface Flutter | `flutter test` | **11 aprovados** |
| Análise Dart | `flutter analyze` | Sem problemas |
| App Windows | `flutter build windows --release` | OK, executado neste PC |
| APK Android | `flutter build apk --release` | OK (53,4 MB). Não instalado em aparelho |

\* `moves_real_cursor_to_each_monitor` move o ponteiro real; executado
manualmente (`cargo test -p rd-input -- --ignored`): **aprovado**.

### Testes que usam o hardware real desta máquina
- Enumeração de monitores: detectou "Gigabyte M32Q" e "M27Q", 2560×1440,
  posições (0,0) e (2560,0), um principal.
- Captura DXGI do monitor principal (GPU híbrida).
- Codificador escolhido automaticamente: **NVIDIA H.264 Encoder MFT
  (hardware)**; Intel Quick Sync também foi detectado.
- Codificação → decodificação: 45/45 quadros (hardware, PSNR 67,7 dB) e 45/45
  (software, PSNR 52,8 dB).
- Pipeline real (captura → NV12 → H.264 → decodificação): hardware 90/90
  quadros a 30 FPS; software 93/93 quadros a 30,8 FPS.
- Injeção de mouse: ponteiro posicionado com precisão de ±2 px em pontos dos
  dois monitores e restaurado.

### Medições (`remotedesk-cli bench`, release, 2560×1440, pior caso: codificando todo quadro)
| Cenário | FPS | Taxa | CPU do processo |
|---|---|---|---|
| NVENC, alvo 30 FPS / 8 Mbit/s | 30,1 | 8,0 Mbit/s | 22% de um núcleo (0,7% do total) |
| NVENC, alvo 60 FPS / 15 Mbit/s | 60,0 | 11,6 Mbit/s | 49% de um núcleo (1,5% do total) |
| Software, alvo 30 FPS | 29,8 | 7,5 Mbit/s | 64% de um núcleo (2,0% do total) |
| NVENC, monitor 2 | 30,1 | — | 19% de um núcleo |

Tempo médio por quadro: captura 0,2 ms · conversão de cor 4,4–6,1 ms ·
codificação ~7 ms. Tela parada não gera quadros (tráfego zero).

### Ponta a ponta com dois processos (mesmo PC, QUIC em 127.0.0.1)
Host (`remotedesk-cli host`) com captura real × cliente (`connect --video
principal --decode`): aprovação manual OK; **241 quadros em 8 s (30,0 FPS),
2560×1440, 100% decodificados**, 8,4 Mbit/s em média, primeiro quadro 5 ms
após o pedido.

### Cobertura de segurança
Etapa 1 (pareamento, códigos, dispositivo desconhecido, revogação, Host
impostor, cliente anônimo, limite de tentativas) — 14 testes de ponta a ponta.
Etapa 2:
- Sessão somente de visualização **não** executa entrada (o Host recusa e avisa).
- Sessão sem permissão de visualização **não** recebe monitores nem vídeo.
- Monitor inexistente gera erro claro.
- Fim da sessão solta teclas e botões pressionados.
- Limites de FPS/taxa aplicados pelo Host.

### Teste manual pelo app (17/11/2026, mesmo PC, usuário)
App 0.2.0 como Host (Acesso remoto ativado pelo usuário) × `remotedesk-cli`
como cliente em 127.0.0.1: pareamento com código exibido no app OK (diálogo
fechou sozinho), pedido de acesso aprovado em **Permitir**, faixa "Sessão
remota ativa" exibida, **ponteiro movido no monitor principal** (confirmado
visualmente pelo usuário), 76 quadros 2560×1440 recebidos e 100%
decodificados (FPS variável porque só há quadros quando a tela muda).

### Teste físico entre dois PCs (18/11/2026, rede doméstica real)
- **PC B (acessado)**: segundo computador, monitor QG270 S3 1920×1080, app 0.2.0
  do pacote portátil (sem ferramentas de desenvolvimento instaladas).
- **PC A (acessa)**: este PC, `remotedesk-cli` 0.2.0, pela rede local.
- Resultado: pareamento pela rede OK, aprovação manual no PC B OK, monitor
  detectado com nome real, **ponteiro do PC B movido remotamente**, vídeo
  1920×1080 recebido com **66/66 quadros decodificados**, picos de 20–23 FPS
  enquanto havia movimento (tela parada não gera quadros).
- Achados (corrigidos na 0.2.1): a CLI não respeitava a duração com a tela
  parada; o PC B tinha um IP público em uma placa de rede (VPN) e o Host o
  listava/aceitava — agora conexões de endereços públicos são recusadas.
- Não verificado: qual codificador o PC B usou (a 0.2.1 da CLI passa a exibir).

## Versão 0.3.0 — teste do pacote de distribuição (06/12/2026)

Mesmo PC (Windows 11, NVIDIA + Intel, 2 monitores **com HDR ligado**, branco SDR 480 nits):
- Instalador por usuário: arquivos, atalho e entrada de desinstalação OK.
- App instalado: cadastro por endereço + código pela interface, Conectar,
  vídeo 30 FPS (NVENC), troca de monitor, tela cheia, desconexão e remoção do
  computador — OK. Host de teste: `remotedesk-cli` local (127.0.0.1).
- **Defeito encontrado e corrigido:** imagem estourada com HDR.
- Desinstalador removeu programa, atalho e registro; versão portátil abriu.
- Binários verificados: sem nome de usuário ou caminhos pessoais.
- Não testado: mouse/teclado pelo visualizador gráfico (evitado por ser o
  mesmo PC), visualizador entre dois computadores, APK em aparelho.

## Pendentes (testes físicos)

| Item | Situação |
|---|---|
| App como Host + outro dispositivo pela rede local | Aguardando teste com o segundo PC (roteiro abaixo) |
| Firewall do Windows em rede real | Aguardando teste físico |
| GPU AMD / somente Intel / sem aceleração | Sem hardware disponível; o caminho por software foi testado |
| Windows 10 | Sem ambiente disponível |
| App Android no Galaxy Tab S9+ | Etapa 4 |

## Roteiro de teste físico — versão 0.2.0 (dois PCs na mesma rede)

**PC A (será acessado)**: abra o RemoteDesk, ative **Acesso remoto** (se o
Windows perguntar, permita somente em **redes privadas**) e clique em
**Adicionar dispositivo**. Anote o endereço e o código.

**PC B (vai acessar)**, no PowerShell, na pasta do `remotedesk-cli.exe`:
```
.\remotedesk-cli.exe --name "PC B" pair <endereço do PC A> <código>
.\remotedesk-cli.exe connect "<nome do PC A>" --video principal --decode --seconds 15 --input-test
```
No PC A, clique em **Permitir**. Esperado: faixa vermelha "Sessão remota
ativa", o ponteiro do PC A se move em um pequeno quadrado e o PC B mostra
~30 FPS com quadros decodificados. Depois, no PC A, teste **Encerrar** e
**Revogar**.
