> ⚠️ **Versão prévia, em desenvolvimento.** Para uso doméstico, entre computadores com autorização de quem os usa.

## Qual arquivo baixar

| Arquivo | Para quê |
|---|---|
| **RemoteDesk-Setup.exe** | Windows 10/11 (64 bits) — instalador, recomendado |
| **RemoteDesk-Portable.zip** | Windows, sem instalar |
| **RemoteDesk.apk** | Android — ⚠️ **ainda não funciona**: abre e mostra um erro |
| SHA256SUMS.txt | Conferência de integridade |

📖 **[Passo a passo de instalação e uso](https://github.com/eesquio/RemoteDesk/blob/main/docs/instalacao.md)**

## Resumo de uso (Windows → Windows, mesma rede)
1. Instale nos dois computadores.
2. No que será acessado: ligue **Acesso remoto** → **Adicionar dispositivo**.
3. No outro: **Adicionar** (endereço + código) → **Conectar**.
4. No computador acessado, clique em **Permitir**.

## Bom saber
- Os programas **não têm assinatura digital**: o Windows SmartScreen vai avisar (Mais informações → Executar assim mesmo). O APK usa assinatura de teste.
- Nunca informe o código de pareamento a desconhecidos.
- Ainda não há transferência de arquivos, som, nem acesso sem aprovação pela interface.

## O que foi testado
Windows 11, GPU NVIDIA/Intel, 2 monitores com HDR: instalação, cadastro, conexão, troca de monitor, tela cheia, desconexão e desinstalação. A conexão **pela interface** foi testada no mesmo computador; entre dois computadores o teste foi feito com a versão 0.2.0 usando a ferramenta de linha de comando. Windows 10, GPUs AMD, redes via Tailscale e Android ainda não foram testados.
