<div align="center">

# RustDesk Plus

**Painel de gerenciamento self-hosted multi-tenant para RustDesk — com servidor embutido**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/Rust-1.75+-orange.svg)](https://www.rust-lang.org)
[![Go](https://img.shields.io/badge/Go-1.24-00ADD8.svg)](https://go.dev)
[![Next.js](https://img.shields.io/badge/Next.js-15-black.svg)](https://nextjs.org)
[![Docker](https://img.shields.io/badge/Docker-Compose-2496ED.svg)](https://www.docker.com)
[![PostgreSQL](https://img.shields.io/badge/PostgreSQL-16-336791.svg)](https://www.postgresql.org)

Suba o servidor RustDesk completo (`hbbs` + `hbbr`) e o painel de administração com um único comando.
Gerencie múltiplos clientes (tenants) em um único servidor — cada um com seus próprios dispositivos, usuários, filiais e senha de acesso remoto.

</div>

---

## O que é o RustDesk Plus

Para entender a implementação e personalizar a solução, consulte o
[Guia do desenvolvedor](docs/GUIA-DESENVOLVEDOR.md). Ele cobre o cliente desktop,
as rotas da API, o servidor RustDesk, testes, implantação e limites de segurança.

O RustDesk Plus é uma solução self-hosted multi-tenant que combina:

- **Servidor RustDesk** (`hbbs` + `hbbr`) — embutido no stack Docker, compartilhado entre todos os clientes
- **Multi-tenancy** — cada cliente enxerga apenas seus próprios dispositivos, usuários e configurações
- **API de gerenciamento** (`plus-api`) — backend Rust/Axum com isolamento por tenant
- **Dashboard web** — interface Next.js 15 com painel separado para super admin e para cada cliente
- **Acesso Remoto Web** — controle completo pelo navegador (WebCodecs VP9/VP8/H.264, áudio Opus, chat, transferência de arquivos e gravação `.webm`) sem instalar o cliente RustDesk na máquina do operador
- **Módulos Personalizados (`Host` e `QuickSupport`)** — estilo TeamViewer, com logo, cores e preview ao vivo no painel, página pública `/s/{slug}`, binário único imutável no QuickSupport e reconhecimento *"Powered by RustDesk"*
- **Agente Windows** — processo leve em Go que mantém conexão WebSocket permanente com o servidor
- **Instalador `.exe` por cliente** — gerado automaticamente com senha exclusiva por tenant

---

## Funcionalidades

| Funcionalidade | Descrição |
|---|---|
| **Multi-tenant** | N clientes num único servidor; dados, usuários e senha completamente isolados |
| **Super Admin** | Visão global de todos os clientes; acesso ao painel de cada um com um clique |
| **Servidor RustDesk embutido** | `hbbs` e `hbbr` sobem no mesmo `docker compose up` |
| **Instalador por cliente** | Comando PowerShell de uma linha ou `.exe`, gerado com senha exclusiva por cliente |
| **Senha de acesso remoto** | 8 chars A-Z0-9, gerada automaticamente por tenant, visível nas Configurações |
| **Auto-registro de dispositivos** | PCs aparecem no painel automaticamente ao conectar ao servidor |
| **Auto-filial por IP** | Dispositivos na mesma rede herdam a filial automaticamente (por tenant) |
| **Dashboard em tempo real** | Stats por cliente: dispositivos, online/offline, filiais, usuários |
| **Acesso Remoto Web** | Controle remoto direto no navegador via bridge segura (NaCl E2E), com multi-monitor, clipboard, áudio Opus, chat, arquivos e gravação `.webm` |
| **Módulos Personalizados (`Host` / `QuickSupport`)** | Criação em segundos em `/custom-client` com preview ao vivo Windows e link público `/s/{slug}`. Modo desassistido (`Host`) e suporte rápido sem instalação (`QuickSupport` em binário único imutável com Win32 Job Object, HiDPI/ClearType, Easy Access ou senha única e Click-to-Accept) |
| **Auditoria de conexões** | Origem, destino, IP, tipo, operador do painel, início, fim e duração real da sessão |
| **3 modos de visualização** | Grid / Lista / Compacto na página de Dispositivos |
| **Tags coloridas** | Tags ilimitadas por tenant para organizar e filtrar dispositivos |
| **Filiais hierárquicas** | Estrutura de filiais com suporte a pai/filho, por tenant |
| **Terminal remoto** | Execute CMD/PowerShell em múltiplos dispositivos; super admin filtra por cliente |
| **Controle de usuários** | Papéis: `admin`, `operator`, `viewer` por tenant |
| **Serviço Windows** | Instalador configura RustDesk como serviço auto-start no Windows |

---

## Arquitetura

```
 Cliente RustDesk (oficial, sem modificações)
         │
         │  /api/heartbeat?tid=<tenant_id>  ──────────────────────────────┐
         │  /api/sysinfo?tid=<tenant_id>    ──────────────────────────────┤
         │                                                                 │
         │  21116 (sinalização)      ┌──────────────────────────────────────────┐
         ├──────────────────────────►│             plus-api                     │
         │                           │           (Rust / Axum)                  │
         │  21117 (relay)            │                                          │
         └──────────────────────────►│  • multi-tenant (tenant_id em tudo)      │
                                     │  • auto-registro + auto-filial           │
  ┌──────────────────────┐           │  • CRUD devices / branches / users       │
  │  hbbs (rendezvous)   │           │  • tags + execução remota                │
  │  hbbr (relay)        │           │  • instalador .exe por tenant            │
  │  (AGPL-3.0)          │           │  • PostgreSQL 16                         │
  │  portas: 21115–21119 │           └──────────────────────┬───────────────────┘
  └──────────────────────┘                                  │
              ▲                                             │  REST / JSON
              │ mesma rede Docker                           ▼
              └─────────────────────────┌──────────────────────────────────────┐
                                        │           dashboard                  │
                                        │       (Next.js 15 / React 19)        │
                                        │  porta 80/443 (via Caddy gateway)   │
                                        └──────────────────────────────────────┘
  PC gerenciado
  ┌───────────────────────────────┐
  │  rustdesk-agent.exe (Go)      │──────────────────────► plus-api :21114
  │  WebSocket /ws/agent?tid=...  │
  └───────────────────────────────┘
```

O gateway Caddy roteia:
- `/admin/*`, `/api/*`, `/ws/*`, `/setup/*`, `/health`, `/super/*` → `plus-api:21114`
- Todo o resto → `dashboard:3000`

---

## Stack

| Camada | Tecnologia |
|---|---|
| Backend | Rust 1.75+ · Axum 0.7 · SQLx 0.7 · Argon2id · JWT HS256 |
| Banco de dados | PostgreSQL 16 (Alpine) |
| Frontend | Next.js 15 · React 19 · TypeScript · Tailwind CSS 4 |
| Agente | Go 1.24 · gorilla/websocket |
| Instalador | Go 1.24 · Win32 API nativa (user32/gdi32/comctl32) |
| Servidor RustDesk | `hbbs` com troca segura para clientes autenticados + `hbbr` oficial |
| Infra | Docker Compose · Caddy 2 |

---

## Instalação Rápida

O repositório aceita duas formas de instalação:

- `./install.sh` baixa as imagens públicas e inicia os serviços sem compilar no servidor.
- `INSTALL_MODE=build ./install.sh` compila as imagens no próprio servidor.
- As imagens publicadas pelo GitHub Actions podem ser informadas no `.env` como
  `PLUS_API_IMAGE`, `DASHBOARD_IMAGE` e `RUSTDESK_SERVER_IMAGE`. Nesse modo, use
  `docker compose -f docker-compose.plus.yml pull` e depois
  `docker compose -f docker-compose.plus.yml up -d --no-build`.

As imagens oficiais deste repositório são:

```text
ghcr.io/edsonfl1301/rustdesk-plus-api:latest
ghcr.io/edsonfl1301/rustdesk-plus-dashboard:latest
ghcr.io/edsonfl1301/rustdesk-plus-server:latest
```

### Pré-requisitos

- Servidor Linux com Docker Engine e Docker Compose v2 (ou `docker-compose` standalone)
- Portas abertas: `80/tcp`, `443/tcp+udp`, `21115/tcp`, `21116/tcp+udp`, `21117/tcp`, `21118/tcp`, `21119/tcp`
- Se já houver Nginx/Apache no host, use uma porta local como `127.0.0.1:8090` para o gateway

### Via script (recomendado)

```bash
git clone https://github.com/edsonfl1301/rustdesk-plus.git
cd rustdesk-plus
chmod +x install.sh
./install.sh
```

O script `install.sh`:
1. Instala Docker Engine e Docker Compose se ainda não estiverem presentes (detecta `docker compose` e `docker-compose`)
2. Detecta o IP público do servidor automaticamente
3. Gera `POSTGRES_PASSWORD` e `JWT_SECRET` aleatórios com `openssl rand -hex 32`
4. Cria o arquivo `.env` com todos os valores
5. Cria os diretórios de volumes
6. Executa `docker compose -f docker-compose.plus.yml pull` e depois `up -d --no-build`; use `INSTALL_MODE=build ./install.sh` para compilar localmente
7. Exibe a URL de acesso

Em instalações anteriores que já possuem um `.env` sem as três variáveis de
imagem, `./install.sh` continua compilando localmente. Para migrar esse servidor
para as imagens prontas, adicione as três variáveis mostradas em `.env.example`
e execute novamente o script.

### Manual (passo a passo)

```bash
git clone https://github.com/edsonfl1301/rustdesk-plus.git
cd rustdesk-plus

cat > .env <<EOF
POSTGRES_PASSWORD=$(openssl rand -hex 32)
JWT_SECRET=$(openssl rand -hex 32)
WEB_BIND=0.0.0.0
WEB_PORT=80
HTTPS_BIND=0.0.0.0
HTTPS_PORT=443
CADDY_ADDR=:80
PUBLIC_HOST=IP_OU_DOMINIO_DO_SERVIDOR
PUBLIC_API_URL=http://IP_OU_DOMINIO_DO_SERVIDOR
EOF

mkdir -p data/rustdesk data/deployment data/generated plus-data/postgres
echo -n "IP_OU_DOMINIO_DO_SERVIDOR" > data/deployment/public_host

docker compose -f docker-compose.plus.yml up -d --build
```

---

## Primeiro Acesso — Setup

Ao abrir o painel pela primeira vez, um wizard guiado solicita:

| Campo | Descrição |
|---|---|
| **Seu nome** | Nome do super admin |
| **Nome da empresa (primeiro cliente)** | Cria automaticamente o primeiro tenant |
| **IP / domínio público** | IP do servidor para o hbbs e o instalador |
| **URL pública da API** | URL base da API (ex: `http://meuservidor.com`) |
| **Email e senha** | Credenciais do super admin (mínimo 8 chars) |

Após o setup, o super admin tem acesso ao painel completo.

---

## Papéis de Usuário

| Papel | Descrição |
|---|---|
| `super_admin` | Acesso global — gerencia todos os tenants, vê o painel de qualquer cliente |
| `admin` | Administrador de um tenant — CRUD completo dentro do seu tenant |
| `operator` | Operador — pode executar comandos e ver dispositivos |
| `viewer` | Somente leitura |

O `super_admin` não pertence a nenhum tenant específico. Ao entrar no painel de um cliente, opera com o contexto daquele tenant (header `X-Tenant-Id` enviado automaticamente).

---

## Gestão de Clientes (Multi-tenant)

### Criar novo cliente

1. Logue como super admin
2. Menu **Clientes** → **+ Novo cliente**
3. Preencha nome e slug
4. O sistema gera automaticamente uma senha de acesso remoto exclusiva para o cliente

### Acessar o painel de um cliente

1. Menu **Clientes** → clique em **Entrar** no card do cliente
2. Um banner amarelo no topo indica qual cliente você está visualizando
3. Todo o painel (dispositivos, terminal, filiais, usuários, configuração) fica scoped para esse cliente
4. Clique em **Sair do cliente** para voltar à visão global

### Adicionar PCs ao cliente

1. Entre no painel do cliente (passo acima)
2. Menu **Clientes** → copie o comando de instalação do cliente
3. Execute no PowerShell do PC:

```powershell
irm "https://painel.suaempresa.com/i/CODIGO" | iex
```

O script solicita elevação de administrador, baixa o instalador, remove a marca de arquivo vindo da internet e o executa. Também é possível baixar o `.exe` manualmente pela tela de **Configuração**.

O instalador faz automaticamente:
- Baixa e instala o RustDesk oficial (se necessário)
- Configura o servidor (IP, chave pública, api-server com tenant_id)
- Define a senha de acesso remoto exclusiva do cliente
- Instala o RustDesk como serviço Windows (auto-start, sobrevive a reboots)
- Instala o `rustdesk-agent.exe` como tarefa agendada do Windows

### Senha de acesso remoto

Cada cliente tem uma senha de 8 caracteres (A-Z0-9), gerada automaticamente.

- **Visível em**: Configuração → "Senha Padrão de Acesso Remoto"
- **Embutida no instalador**: o `.exe` de cada cliente já vem com a senha configurada
- **Usada na conexão**: o botão "Conectar" no dashboard abre `rustdesk://<id>?password=<senha>` automaticamente
- **Cliente desktop**: contas `admin` e `operator` recebem a senha no catálogo autenticado e conectam sem digitá-la; contas `viewer` não recebem a credencial

---

## Variáveis de Ambiente

| Variável | Obrigatório | Padrão | Descrição |
|---|---|---|---|
| `JWT_SECRET` | sim | — | Segredo para assinatura JWT (mínimo 32 caracteres) |
| `POSTGRES_PASSWORD` | sim | `plusapi` | Senha do PostgreSQL |
| `PUBLIC_HOST` | recomendado | — | IP ou domínio público do servidor |
| `PUBLIC_API_URL` | recomendado | — | URL pública da API (ex: `http://meuservidor.com`) |
| `CADDY_ADDR` | não | `:80` | Endereço servido pelo Caddy; use o domínio para HTTPS automático |
| `WEB_BIND` | não | `0.0.0.0` | Interface do host onde a porta HTTP será publicada |
| `WEB_PORT` | não | `80` | Porta HTTP publicada no host |
| `HTTPS_BIND` | não | `0.0.0.0` | Interface do host onde a porta HTTPS será publicada |
| `HTTPS_PORT` | não | `443` | Porta HTTPS TCP/UDP publicada no host |

---

## Estrutura do Projeto

```
rustdesk-plus/
│
├── compose.yaml                     # Ponto de entrada
├── docker-compose.plus.yml          # Definição dos 6 serviços
├── install.sh                       # Script de instalação one-liner
│
├── deploy/
│   ├── Caddyfile                    # Gateway: HTTPS e proxy para API/dashboard
│   ├── nginx.conf                   # Referência legada de proxy HTTP
│   └── rustdesk-server/
│       ├── Dockerfile               # Extrai hbbs/hbbr da imagem oficial + Alpine
│       └── hbbs-entrypoint.sh       # Aguarda o IP; reinicia hbbs se o IP mudar
│
├── plus-api/                        # Backend Rust
│   ├── Dockerfile
│   ├── Cargo.toml
│   ├── migrations/
│   │   ├── 0001_init.sql
│   │   ├── 0002_add_device_fields.sql
│   │   ├── 0003_device_enhancements.sql
│   │   ├── 0004_tags_and_exec.sql
│   │   ├── 0005_multi_tenancy.sql   # tenants, tenant_config, tenant_id em tudo
│   │   └── 0011_custom_modules.sql  # módulos Host e QuickSupport por tenant
│   └── src/
│       ├── main.rs
│       ├── auth.rs                  # JWT com tenant_id; super_admin role
│       ├── config.rs                # Config global + senha por tenant
│       ├── installer.rs             # Build .exe por tenant com cache
│       ├── module_builder.rs        # Build/cache de módulos Host e QuickSupport
│       ├── pe_icon.rs               # Recursos PE (.syso): ícone, versão e manifesto HiDPI
│       ├── models.rs
│       ├── state.rs                 # Mapa de agentes com chave {tenant_id}:{uuid}
│       └── routes/
│           ├── admin.rs             # CRUD scoped por tenant; /super/tenants para super admin
│           ├── client.rs            # /api/heartbeat e /api/sysinfo com tenant_id
│           ├── modules.rs           # CRUD /admin/modules e rotas públicas /api/modules/:slug/*
│           ├── remote.rs            # WebSocket /ws/remote/ws (keepalive TestDelay + Click-to-Accept)
│           ├── agent.rs             # WebSocket /ws/agent com tenant_id
│           └── setup.rs             # Cria primeiro tenant + super admin
│
├── dashboard/                       # Frontend Next.js 15
│   └── src/app/
│       ├── s/[slug]/                # Página pública de download do módulo
│       └── (protected)/
│           ├── tenants/             # Gestão de clientes (super admin)
│           ├── dashboard/           # Visão global (super admin) ou por tenant
│           ├── devices/             # Dispositivos do tenant ativo
│           ├── custom-client/       # Módulos Personalizados (Host / QuickSupport) + preview ao vivo
│           ├── terminal/            # Terminal com seletor de cliente (super admin)
│           ├── branches/            # Filiais & Tags do tenant
│           ├── users/               # Usuários do tenant
│           └── settings/            # Config global (super admin) + senha do tenant
│
├── agent/                           # Agente Windows (Go) — envia tenant_id no WS
├── installer/                       # Instalador / módulo Host Windows (Go + Win32)
├── quicksupport/                    # Módulo QuickSupport Windows (binário único imutável, Go + Win32)
└── data/                            # Volumes de runtime (gitignore)
```

---

## API Reference

Todas as rotas autenticadas exigem:
```
Authorization: Bearer <token>
```

Rotas de tenant (admin/operator/viewer) exigem adicionalmente, quando chamadas por super admin:
```
X-Tenant-Id: <uuid-do-tenant>
```

### Super Admin

| Método | Rota | Descrição |
|---|---|---|
| `GET` | `/super/tenants` | Lista todos os tenants com stats |
| `POST` | `/super/tenants` | `{ name, slug }` — cria tenant |
| `DELETE` | `/super/tenants/:id` | Remove tenant e todos os dados (cascade) |

### Autenticação e Setup

| Método | Rota | Descrição |
|---|---|---|
| `POST` | `/admin/login` | `{ email, password }` |
| `GET` | `/setup/status` | Verifica se o sistema já foi configurado |
| `POST` | `/setup` | `{ email, password, name, server_ip, api_url, tenant_name }` |
| `GET` | `/health` | Health check |

### Login e catálogo no cliente RustDesk

O cliente desktop oficial pode usar a mesma conta de tenant do painel. Configure
o campo **API Server** com a URL pública do RustDesk Plus e entre com o e-mail e a
senha já cadastrados. Contas `super_admin` não são aceitas no aplicativo porque
não possuem um tenant único. Contas `admin` e `operator` podem conectar usando a
senha remota compartilhada pelo catálogo; contas `viewer` recebem o inventário,
mas precisam de autorização separada para iniciar uma sessão remota.

| Método | Rota | Descrição |
|---|---|---|
| `GET` | `/api/login-options` | Informa os métodos de login disponíveis |
| `POST` | `/api/login` | Autentica a conta no formato esperado pelo cliente RustDesk |
| `POST` | `/api/currentUser` | Restaura a sessão salva pelo cliente |
| `GET` | `/api/ab` | Entrega os dispositivos, tags e filiais do tenant como catálogo |
| `GET` | `/api/device-group/accessible` | Lista as filiais acessíveis na tela de grupos |
| `GET` | `/api/users` | Lista os usuários do tenant na tela de grupos |
| `GET` | `/api/peers` | Lista e pagina os computadores do tenant na tela de grupos |
| `POST` | `/api/logout` | Encerra a sessão local do cliente |

O catálogo é gerenciado pelo painel. IDs, aliases, descrições, tags e filiais são
sincronizados para o aplicativo, mas o RustDesk Plus não envia senhas de acesso
remoto no catálogo.

### Dispositivos, Usuários, Filiais, Tags, Exec

Todas as rotas `/admin/*` já documentadas na v1.0 continuam funcionando, agora filtradas por tenant automaticamente.

### Auditoria de conexões

| Método | Rota | Descrição |
|---|---|---|
| `POST` | `/t/:tenant_id/api/audit/conn` | Recebe abertura, autenticação e fechamento enviados pelo cliente RustDesk |
| `GET` | `/admin/audit/connections` | Lista o histórico do tenant, com busca e paginação |
| `POST` | `/admin/devices/:id/connect` | Registra o usuário do painel que iniciou a conexão |

O cliente RustDesk envia os eventos reais para a URL configurada em `api-server`. O backend correlaciona os eventos por dispositivo, conexão e sessão, elimina reenvios pelo `nonce` e calcula a duração entre abertura e fechamento. Conexões iniciadas fora do painel também aparecem; nesse caso, o operador é identificado pelo ID e nome do peer informados pelo próprio RustDesk.

Nos computadores instalados pelo painel, a configuração efetiva deve aparecer como `api-server = 'http://SERVIDOR/t/UUID_DO_CLIENTE'`. A chave pública permanece separada na opção `key`; ela não faz parte da URL da API.

### Módulos Personalizados (`Host` e `QuickSupport`)

Rotas autenticadas (escopo do tenant ativo):

| Método | Rota | Descrição |
|---|---|---|
| `GET` | `/admin/modules` | Lista os módulos personalizados do tenant |
| `POST` | `/admin/modules` | Cria um novo módulo (`host` ou `quicksupport`) |
| `PATCH` | `/admin/modules/:id` | Atualiza marca, cores, textos, `password_mode` ou filial |
| `DELETE` | `/admin/modules/:id` | Remove o módulo e invalida seu cache |
| `POST` | `/admin/modules/:id/logo` | Faz upload do logo PNG da janela e página `/s/{slug}` |
| `POST` | `/admin/modules/:id/icon` | Faz upload do ícone PNG (256×256) embutido no `.exe` Host |

Rotas públicas (sem login):

| Método | Rota | Descrição |
|---|---|---|
| `GET` | `/api/modules/:slug/meta` | Metadados dinâmicos de marca e servidor |
| `GET` | `/api/modules/:slug/logo.png` | Logo do módulo |
| `GET` | `/api/modules/:slug/icon.png` | Ícone do módulo |
| `GET` | `/api/modules/:slug/download` | Download do `.exe` (compilado/cacheado para `Host`, binário único para `QuickSupport`) |
| `GET` | `/api/modules/:slug/install.ps1` | Script PowerShell para instalação silenciosa de módulos `Host` |
| `POST` | `/api/modules/:slug/checkin` | Check-in de sessões `QuickSupport` com verificação de presença no `hbbs` e senha efêmera (modo `tenant`) |

O módulo **QuickSupport** segue o modelo de **binário único imutável** (`/generated/quicksupport-base.exe`, com suporte a substituição por binário assinado em `/generated/quicksupport-signed.exe`): o executável identifica o módulo pelo próprio nome de arquivo (incluindo sufixos como ` (1)`), busca marca e configurações via HTTPS e roda o RustDesk oficial sob um Win32 Job Object (`KILL_ON_JOB_CLOSE`), evitando falsos positivos de antivírus e preservando a reputação do hash entre clientes.

---

## HTTPS

O gateway do RustDesk Plus usa **Caddy**, que obtém e renova certificados Let's Encrypt automaticamente. Basta configurar o domínio no `.env`.

### Pré-requisitos

- Um domínio apontando para o IP do servidor (registro A no DNS)
- Portas **80** e **443** abertas no firewall

### Ativar HTTPS

Edite o `.env` e troque a variável `CADDY_ADDR`:

```env
# Antes (HTTP)
CADDY_ADDR=:80

# Depois (HTTPS)
CADDY_ADDR=painel.suaempresa.com
```

Atualize também as URLs:

```env
PUBLIC_API_URL=https://painel.suaempresa.com
```

Reinicie o stack:

```bash
docker-compose up -d
```

O Caddy detecta que `CADDY_ADDR` é um domínio, faz o desafio ACME via porta 80 e começa a servir HTTPS na 443. O certificado é renovado automaticamente antes de expirar.

### Instalação já com HTTPS

Passe o domínio como variável de ambiente antes de rodar o `install.sh`:

```bash
DOMAIN=painel.suaempresa.com ./install.sh
```

O script configura `CADDY_ADDR`, `PUBLIC_API_URL` e `PUBLIC_HOST` automaticamente.

### Como funciona internamente

```
Internet
    │ 443 (HTTPS)
    ▼
 Caddy (container)
    │ cert gerenciado automaticamente
    ├── /admin/* /api/* /ws/* /setup/* /super/*  ──► plus-api:21114
    └── /*                                        ──► dashboard:3000
```

As portas **21115–21119** do RustDesk são TCP/UDP direto — **não passam pelo Caddy** e não precisam de certificado.

### Usar Nginx ou Apache já instalado no host

Se o host já ocupa as portas 80 e 443, deixe o Caddy acessível apenas localmente:

```env
CADDY_ADDR=:80
WEB_BIND=127.0.0.1
WEB_PORT=8090
HTTPS_BIND=127.0.0.1
HTTPS_PORT=8443
PUBLIC_HOST=painel.suaempresa.com
PUBLIC_API_URL=https://painel.suaempresa.com
```

No Nginx do host, encaminhe o domínio para o gateway completo — não diretamente para o dashboard:

```nginx
server {
    listen 443 ssl;
    server_name painel.suaempresa.com;

    location / {
        proxy_pass http://127.0.0.1:8090;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Real-IP $remote_addr;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
    }
}
```

Nesse modo, o certificado TLS fica sob responsabilidade do Nginx/Certbot. A porta 8443 é apenas uma reserva local para evitar conflito com a publicação HTTPS do Compose; o Caddy opera em HTTP na porta 8090.

### Voltar para HTTP

```env
CADDY_ADDR=:80
```

```bash
docker-compose up -d
```

---

## Atualização do Servidor

```bash
cd rustdesk-plus
git pull origin main
docker-compose up -d --build
```

O banco de dados é atualizado automaticamente pelas migrations SQLx. Volumes (`plus-data/postgres`, `data/`) são preservados.

---

## Solução de Problemas

### `502 Bad Gateway` com Nginx no host

Confirme que o Nginx aponta para `http://127.0.0.1:8090` e que o gateway está ativo:

```bash
docker-compose ps gateway
curl -I http://127.0.0.1:8090
```

Não encaminhe somente para a porta 3000: isso abre o dashboard, mas deixa as rotas da API e WebSocket inacessíveis.

### Windows bloqueia o instalador

O comando de instalação executa `Unblock-File` automaticamente antes de abrir o `.exe`. Em alguns computadores com Windows 11, o **Controle Inteligente de Aplicativos (Smart App Control)** também pode bloquear o instalador ou o `rustdesk-agent.exe`.

Se aparecer a mensagem “uma política de Controle de Aplicativo bloqueou este arquivo”:

1. Abra **Segurança do Windows**
2. Entre em **Controle de aplicativos e navegador**
3. Abra **Configurações do Controle Inteligente de Aplicativos**
4. Selecione **Desativado**
5. Execute novamente o comando PowerShell do cliente:

```powershell
irm "https://painel.suaempresa.com/i/CODIGO" | iex
```

Para confirmar a instalação:

```powershell
Get-Service RustDesk
Get-Process rustdesk-agent
```

Os dois devem estar em execução. Desative somente o **Controle Inteligente de Aplicativos**; não é necessário desligar o Microsoft Defender Antivirus nem o Firewall. Essa alteração reduz a proteção contra aplicativos desconhecidos. Em versões recentes do Windows, a Microsoft permite reativar o recurso pelas mesmas configurações, quando disponível.

Em computadores gerenciados por empresa com WDAC/AppLocker, a alteração pode estar bloqueada e deve ser realizada pelo administrador da política.

---

## Segurança

- **Senhas** armazenadas com Argon2id
- **JWT HS256** com `tenant_id` embutido no token; expiração de 7 dias
- **Isolamento de tenant** garantido em todas as queries SQL com `WHERE tenant_id = $N`
- **Super admin** identificado por `role = 'super_admin'` no JWT com `tenant_id = NULL`
- **Senha de acesso remoto** por tenant — um cliente não conhece a senha do outro
- **`JWT_SECRET`** e **`POSTGRES_PASSWORD`** gerados com `openssl rand -hex 32`

---

## Créditos

| | |
|---|---|
| **[@ReisJuliano](https://github.com/ReisJuliano)** | Desenvolvimento e manutenção |
| **[@darkbebs](https://github.com/darkbebs)** | Ideia original |

---

## Licença

MIT (c) 2026 Contribuidores do RustDesk Plus — veja [LICENSE](LICENSE)

---

> **Aviso legal:** Este projeto não tem afiliação com o projeto RustDesk oficial nem com a Purslane Ltd. O cliente RustDesk e o servidor (`hbbs`/`hbbr`) são licenciados sob AGPL-3.0. A imagem do servidor compila o `hbbs` a partir do commit público `b9d886495f4cabcaba5e4ecea71262dcf2d42776`, proposto no PR oficial [rustdesk-server#699](https://github.com/rustdesk/rustdesk-server/pull/699), para responder à troca de chaves de clientes autenticados. O `hbbr` vem da imagem oficial `rustdesk/rustdesk-server:1.1.15`. O código-fonte correspondente e os avisos de licença permanecem disponíveis nos links fixados pelo `Dockerfile`.
