# Como instalar e usar o RemoteDesk

> ⚠️ **Versão prévia.** O projeto ainda está em desenvolvimento. Use em casa,
> entre computadores seus ou de quem autorizou.

Baixe os arquivos em
**[Releases](https://github.com/eesquio/RemoteDesk/releases)**.

| Arquivo | Para quê |
|---|---|
| `RemoteDesk-Setup.exe` | Instalar no Windows (recomendado) |
| `RemoteDesk-Portable.zip` | Usar no Windows sem instalar |
| `RemoteDesk.apk` | Android — **ainda não funciona** (veja abaixo) |
| `SHA256SUMS.txt` | Conferir se o download chegou íntegro |

**Requisitos:** Windows 10 (versão 1809 ou mais nova) ou Windows 11, 64 bits.
Não precisa de placa de vídeo dedicada.

## 1. Instalar (nos dois computadores)

1. Execute o `RemoteDesk-Setup.exe`.
2. O programa ainda não tem assinatura digital. Se aparecer "O Windows protegeu
   o computador", clique em **Mais informações → Executar assim mesmo**. Baixe
   somente pela página de Releases deste repositório.
3. Não é preciso ser administrador para instalar.

Na versão portátil, extraia o `.zip` e abra `RemoteDesk\remotedesk.exe`.

Os dois computadores precisam usar **a mesma versão**.

## 2. No computador que será acessado

1. Abra o RemoteDesk e ligue **Acesso remoto**.
2. Se o Firewall do Windows perguntar, permita em **Redes privadas**.
   (Confira em Configurações → Rede e Internet se a sua rede de casa está como
   "Privada".)
3. Clique em **Adicionar dispositivo**. Aparecem um **endereço** e um
   **código** de 8 dígitos (vale 5 minutos).

## 3. No computador que vai acessar

1. Em **Meus Computadores**, clique em **Adicionar**.
2. Escolha o computador encontrado na rede (ou digite o endereço) e informe o
   código.
3. Clique em **Conectar**.
4. No outro computador, alguém precisa clicar em **Permitir**.

Na tela remota há botões para trocar de monitor, ajustar o tamanho, enviar
atalhos (tecla Windows, Alt+Tab…) e usar tela cheia. O **X** desconecta.

## Segurança

- Só entra quem você cadastrou **e** aprovou.
- **Nunca passe o código para desconhecidos** e não aceite pedidos de acesso
  que você não esperava. Golpistas pedem exatamente isso.
- Em "Dispositivos Autorizados", use **Revogar** para tirar o acesso.
- Não abra portas no roteador. O programa recusa conexões vindas da internet.

## Casas diferentes

O RemoteDesk funciona na mesma rede. Entre redes diferentes é preciso uma rede
privada como o [Tailscale](https://tailscale.com/) nos dois computadores, usando
o endereço do Tailscale no cadastro. **Este cenário ainda não foi testado.**

## O que ainda não existe

- **Android:** o APK abre, mas mostra um erro e não conecta. A proteção de
  chaves e a tela de acesso para Android ainda serão desenvolvidas.
- Acesso sem alguém clicar em "Permitir" (pela interface).
- Transferência de arquivos e área de transferência.
- Som.
- Controle da tela de login, de janelas de administrador e do aviso de
  segurança do Windows (UAC).

## Problemas comuns

| Problema | O que fazer |
|---|---|
| Não encontra o computador | Confira se o Acesso remoto está ligado, se os dois estão na mesma rede e digite o endereço manualmente |
| "O computador não respondeu" | Libere o RemoteDesk no Firewall (rede privada) do computador acessado |
| "Código incorreto ou expirado" | Gere um novo em "Adicionar dispositivo" |
| Várias tentativas erradas | Aguarde 5 minutos |

## Desinstalar

Configurações → Aplicativos → RemoteDesk → Desinstalar. A identidade e as
autorizações ficam em `%LOCALAPPDATA%\RemoteDesk`; apague essa pasta se quiser
remover tudo.
