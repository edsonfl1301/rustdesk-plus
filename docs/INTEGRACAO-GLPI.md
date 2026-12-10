# Integração GLPI com RustDesk Plus

O plugin [Integração GLPI + RustDesk](https://github.com/edsonfl1301/glpi-plugins-edson-lima/tree/main/plugins/glpirustdesk)
consulta a presença do inventário e registra lançamentos de conexão. A integração
fica desabilitada até que a API receba um token e o UUID de um tenant.

## No RustDesk Plus

1. Instale uma revisão ou imagem da API que inclua as rotas descritas neste guia.
   Em um servidor novo, use o modo de compilação do instalador documentado no
   README até ter uma imagem publicada que inclua este código.
2. Complete o assistente inicial. Identifique o UUID do tenant que o GLPI vai
   sincronizar e gere uma credencial exclusiva e aleatória para essa integração.
3. No `.env` privado do RustDesk Plus, configure `GLPI_INTEGRATION_TOKEN` com
   a credencial e `GLPI_INTEGRATION_TENANT_ID` com o UUID. Os exemplos do
   repositório deixam ambos vazios. Restrinja as permissões do arquivo e
   mantenha o valor fora do Git e dos logs.
4. Recrie o serviço da API para carregar as variáveis. O Caddy e o exemplo Nginx
   já encaminham `/integration/*` para a API. Se houver um proxy externo,
   encaminhe esse caminho preservando o cabeçalho `Authorization`.

## No GLPI

1. Instale e ative o plugin `glpirustdesk`. Informe na configuração o endereço
   HTTPS do RustDesk Plus e o mesmo UUID de tenant.
2. Disponibilize a mesma credencial como `GLPI_RUSTDESK_PLUS_TOKEN` no
   ambiente PHP ou no arquivo protegido `glpirustdesk.token` do diretório de
   configuração do GLPI. Garanta acesso apenas às contas de serviço que
   executam a sincronização web e CLI.
3. Execute **Sincronizar dispositivos agora** e confira a data da última
   sincronização, a ausência de erro e a presença de um dispositivo conhecido.
   Depois, confirme que uma execução automática de `SyncDevices` também
   atualiza a data.

## Contrato e testes

| Requisição | Resultado esperado |
| --- | --- |
| `GET /integration/devices` | Lista JSON dos dispositivos do tenant autorizado. Aceita filtros opcionais `search` e `online`. |
| `GET /integration/devices/:id` | Detalhe de um dispositivo ativo do tenant. Dispositivos inexistentes, removidos ou de outro tenant retornam 404. |
| `POST /integration/devices/:id/connect` | Registra um lançamento na auditoria e devolve `audit_id`. A requisição apenas registra o lançamento. |

As três rotas exigem `Authorization: Bearer <token>`. Teste a recusa sem
credencial e com credencial inválida. Com a credencial válida e
`X-Tenant-Id` de outro tenant, a API deve responder 403. Verifique o inventário
correto e a ausência de campos de senha na resposta. Use um ambiente isolado
para testar o registro de lançamento. Uma resposta 200 em `/health` cobre
somente a disponibilidade básica do serviço.
