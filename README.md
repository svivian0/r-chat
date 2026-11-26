# Coffee Chat ☕

Chat em Rust com Coffee Shops temáticos, tópicos públicos no estilo de um fórum/chan e conversas privadas por @. Frontend sem framework, bundler, CDN ou dependências JavaScript: HTML, CSS e JS. Temas pastel claro (creme/bege) e escuro (cinza/concreto), com layout responsivo.

## Executar

Requisitos: Rust estável com suporte à edição 2024, compilador C para SQLite e Python 3 para o gerador de configuração. O `Cargo.lock` acompanha o projeto para builds reproduzíveis.

```bash
python3 scripts/setup.py
cargo run --locked
```

Nesta máquina também foi preparado um executável otimizado em `target/release/coffee-chat`. Para iniciar usando esse executável, rode `./scripts/run.sh`. Se ainda não houver executável, o script usa `cargo run --locked` quando Rust estiver instalado no PATH. O compilador usado nesta sessão foi instalado temporariamente em `/tmp`, sem modificar seu perfil de shell.

Abra **http://localhost:3000**. Use esse endereço exato, correspondente a `APP_URL`, para manter a proteção de origem. O script cria `.env` com permissão 600 e senha aleatória exclusiva. Não sobrescreve uma configuração existente.

**ADM Master:** identificador `master`; senha no campo `MASTER_PASSWORD` do `.env` local, ignorado pelo Git. A conta e três cafeterias iniciais são criadas no primeiro início. Depois de entrar, clique no perfil para trocar a senha. A troca encerra todas as sessões. A configuração `MASTER_PASSWORD` é somente de bootstrap: alterá-la não redefine uma conta existente. Depois de criar o banco, você pode remover a senha de bootstrap do `.env`.

Banco persistente: `data/coffee.db`, com migrações automáticas, chaves estrangeiras, índices e modo WAL. Não apague `data/` para reiniciar o servidor; basta encerrar com Ctrl+C e executar novamente. A criação inicial é transacional.

Alternativa com Docker (requer Docker e Compose):

```bash
python3 scripts/setup.py
docker compose up --build -d
```

O volume nomeado `coffee_data` guarda o banco do contêiner, separado de `data/` local. O bind publicado é somente no loopback. O Dockerfile está incluído; o build Docker não foi executado neste ambiente.

## Login com Google

A integração OAuth usa Authorization Code, PKCE S256, `state` de uso único e cookie HttpOnly ligado ao navegador. A identidade é obtida diretamente do endpoint HTTPS `userinfo` do Google com o access token recebido pelo servidor. Exige `email_verified=true` e usa o identificador estável `sub`. Os tokens do Google não são salvos nem enviados ao frontend. Contas nunca são vinculadas automaticamente por email ou @, evitando que um login Google obtenha privilégios de uma conta local.

1. No Google Cloud Console, configure a tela de consentimento OAuth e um cliente **Aplicativo da Web**. Se o app estiver em teste, adicione os usuários de teste permitidos pelo Google.
2. Cadastre o URI de redirecionamento exato: `http://localhost:3000/auth/google/callback`.
3. Preencha `GOOGLE_CLIENT_ID` e `GOOGLE_CLIENT_SECRET` no `.env` e reinicie o servidor.
4. Para produção, use o endereço HTTPS do servidor em `APP_URL` e cadastre `https://seu-dominio/auth/google/callback` no Google.

O botão aparece quando ambas as credenciais estão configuradas. Sem credenciais reais, login e cadastro locais funcionam normalmente. A integração com Google precisa ser validada com seu cliente OAuth; não existe uma credencial Google compartilhada embutida no projeto. Contas Google recebem um @ único, que pode ser personalizado no perfil.

Referência oficial: [Google OpenID Connect](https://developers.google.com/identity/openid-connect/openid-connect).

## Usar e administrar

- **Explorar:** busque por nome, tema ou descrição e abra uma cafeteria. Pessoas autenticadas podem ler todos os tópicos públicos.
- **Participar:** entre na cafeteria para iniciar tópicos e responder. O criador recebe o papel de administrador.
- **Tópicos:** cada discussão tem título, mensagem inicial e respostas em tempo real. O histórico usa paginação por cursor.
- **Privadas:** clique em `+` em conversas privadas e informe o @ do destinatário. Apenas os dois participantes leem e escrevem, inclusive quando há um ADM Master no sistema.
- **Administrador:** apaga mensagens e o Coffee Shop completo, promove membros e transfere a função administrativa. A última pessoa administradora não pode ser rebaixada.
- **ADM Master:** modera e apaga qualquer Coffee Shop, mesmo sem ser membro. Seu papel global não é editável pela API de perfil ou membros. Não concede acesso às mensagens privadas de terceiros.
- **Perfil:** altere nome/@ e senha local. O tema fica salvo somente no navegador, sem cookies de rastreamento.

Excluir uma cafeteria remove seus membros, tópicos e mensagens por cascata no SQL. A interface exige digitar o nome antes da exclusão; a operação é permanente.

## Arquitetura e decisões

Monólito modular, adequado ao volume inicial: um processo, um banco relacional e arquivos estáticos. Não exige Redis, servidor JS ou serviços separados. Axum/Tokio atendem HTTP; SQLx gerencia o pool SQLite e transações; SSE transmite invalidações e o cliente busca os dados autorizados. O envio é por HTTP POST, evitando a complexidade desnecessária de um protocolo WebSocket para esse escopo.

| Arquivo | Responsabilidade |
| --- | --- |
| `src/main.rs` | Configuração, bootstrap e ciclo de vida do servidor |
| `src/lib.rs` | Composição das rotas, estado, limites e cabeçalhos de segurança |
| `src/domain.rs` | Validações e decisão de permissão como funções puras |
| `src/auth.rs` | Senhas, sessões, perfil, Google e criação do ADM Master |
| `src/chat.rs` | Casos de uso de cafeterias, tópicos, membros, privadas e eventos |
| `src/error.rs` | Erros públicos consistentes e diagnóstico interno |
| `migrations/` | Esquema SQL versionado e integridade relacional |
| `static/` | Interface sem framework e escape de conteúdo |
| `tests/api.rs` | Testes de integração da API e segurança |

I/O e efeitos ficam nos handlers e banco; validações e regras simples ficam em funções puras. Transações preservam criação de tópico/mensagem inicial, criação de sala/administrador e troca de senha/invalidação de sessões. Consultas parametrizadas evitam concatenar entrada em SQL. SQLite WAL e pool de 5 conexões mantêm leitura concorrente com custo baixo. SSE filtra eventos privados por participante, revalida a sessão e recupera o estado após reconexões. Ctrl+C e SIGTERM encerram também os streams SSE para permitir desligamento gracioso. Um único processo é necessário para o broadcast em memória.

## Segurança e limites práticos

- Senhas com **Argon2id** e salt aleatório; trabalho de hash fora do executor assíncrono e limitado a quatro operações simultâneas.
- Tokens de sessão com 256 bits de aleatoriedade. Somente SHA-256 do token é persistido; cookie HttpOnly, SameSite=Lax e Secure em HTTPS. Validade de sete dias, logout revogável e expiração validada no servidor, inclusive nos eventos SSE.
- Proteção CSRF por cabeçalho obrigatório nas mutações e validação de `Origin`. A aplicação não habilita CORS. OAuth usa validação separada por `state` e PKCE.
- CSP sem scripts inline, escape dos textos exibidos, `nosniff`, referrer restrito e HSTS em HTTPS. Mensagens são texto simples; HTML enviado por usuários não é interpretado.
- Permissões no servidor para cada operação; IDs não bastam para acessar conversas privadas. Dados pessoais e hashes não fazem parte dos DTOs públicos.
- Limite de corpo de 16 KiB, mensagens de 4.000 caracteres e limites por IP em janelas de 60 segundos: 12 operações de autenticação e 120 mutações/conexões SSE. O mapa é limitado em tamanho. IPs de cabeçalhos de proxy não são confiados automaticamente; atrás de proxy os clientes compartilham o limite do IP dele. Para publicação, aplique também limites no proxy por cliente.
- Logs de erro internos não retornam detalhes SQL ao usuário. Os spans HTTP registram apenas método e caminho, sem query string de callbacks OAuth, senhas ou tokens.

**A criptografia aqui cobre senhas, tokens e transporte HTTPS em produção. Mensagens não têm criptografia ponta a ponta nem criptografia em repouso.** O acesso privado é autorização da aplicação; o operador com acesso ao arquivo do banco pode ler os dados. Para dados sensíveis, use disco e backups criptografados e proteja os arquivos do servidor. Não trate este MVP como mensageiro E2E.

A interface lista as 200 cafeterias e 200 conversas mais recentes; membros são limitados a 500 por resposta. Tópicos são paginados em 50 e mensagens em 60. Isso atende à escala inicial pedida; para crescer, adicione paginação global, métricas, recuperação de senha/email, controle de abuso persistente e distribuição de eventos. Não há upload de arquivos, recuperação de senha por email ou entrega de notificações fora do navegador.

## Publicar em um servidor Rust

```bash
cargo build --release --locked
```

Execute `target/release/coffee-chat` na raiz do projeto (a pasta `static/` precisa estar presente), com o banco em volume persistente. Use um usuário de sistema sem privilégios. Configure `APP_URL=https://seu-dominio` e `COOKIE_SECURE=true`; mantenha Rust em `127.0.0.1:3000` atrás de um proxy TLS. Não exponha `.env`, o banco ou o diretório do projeto como raiz de arquivos estáticos. O servidor serve somente `static/`.

Exemplo de Caddy, que provisiona TLS para um domínio apontado para o servidor:

```caddyfile
chat.seu-dominio.com {
    reverse_proxy 127.0.0.1:3000 {
        flush_interval -1
    }
}
```

O proxy deve permitir conexões SSE longas sem buffering. Configure limites por IP no gateway antes de expor à internet. Para backup, pare o processo antes de copiar o banco ou use a API de backup SQLite; copiar apenas o arquivo `.db` em uso sem considerar WAL não é um backup consistente.

O backend requer um processo Rust e armazenamento persistente; uma hospedagem apenas estática ou Cloudflare Worker JS não executa esse servidor. Nenhum deploy externo foi realizado.

## Verificar

```bash
cargo test --locked
cargo fmt --check
node --check static/app.js
```

Os oito testes (um de domínio e sete de integração) cobrem isolamento dos eventos SSE, revogação de sessão em tempo real, papéis e promoção, proteção do último administrador, moderação Master, exclusão em cascata, isolamento de mensagens privadas (também contra Master), senha Argon2/salts, tokens persistidos como hash, login/logout, revogação por troca de senha, CSRF, expiração, limites, paginação, validação, cabeçalhos e rejeição de callback OAuth forjado.
