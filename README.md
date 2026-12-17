# `read-xml`

Motor de alta performance em Rust para leitura recursiva em streaming de documentos fiscais eletrônicos brasileiros (**NF-e**, **NFC-e**, **CT-e**, **GTV-e**, **CT-e Simplificado**, **CT-e OS**, **Eventos/Cancelamentos** e **e-Financeira**) diretamente dentro de arquivos `.zip` (inclusive `.zip`s de 50+ GB e `.zip`s aninhados) e de arquivos `.xml` já descompactados, com tipos em pilha (`Chave`, `Cnpj`, `Cpf`), catálogo oficial de modelos (`ModeloDoc`), correlação transitiva via grafo (`DSU` / *Union-Find*) estratificado por modelo, auditoria nativa contra o XML (`read-xml audit`), exportação para **XLSX** / **CSV** (incluindo o layout de 56 colunas compatível com a Receita Federal), amostragem estratificada em streaming, auditoria de schemas (`-C`) e modo *out-of-core* (`-b`).

---

## Princípios de Fidelidade ao XML

Os arquivos `.xml` autorizados são tratados como a **única fonte da verdade**:

1. **Reter informações existentes no XML**: extrair integralmente valores, tributos, despesas acessórias (`vOutro`), `det/vItem`, `ICMS60` (CT-e), `ICMS61` (monofásico), `ICMSOutraUF`, `clEnq`, `vICMSSTDeson` e metadados fiscais conforme o documento original.
2. **Distinguir rigorosamente ausência, zero real e tag vazia**: campos inexistentes ou sem valor explícito no XML (`""`, `"   "`, `<vDesc/>`) permanecem **ausentes** (`None` / célula vazia tanto no CSV bruto quanto no layout `-r` e no XLSX) — nunca inventados, convertidos em `0.0` ou preenchidos com `<N/D>`. Quando o XML informa zero explícito (`0`, `0.0`, `0.00`), o zero real é preservado integralmente.
3. **Não omitir dados existentes no XML**: preservar dados de remetente, destinatário, tomador, percurso, observações (`xObs` / `infAdic`) e referências estratificadas por modelo (`01..=99`, `55`, `65`, `57`, `64`, `67`, `58`, `62`, `66`, `75`, `76`, `77`, `99` etc.).
4. **Não sobrescrever campos cadastrais**: preservar nomes (`xNome`) e municípios (`xMun`) originais do XML, aplicando votação canônica apenas como *fallback* quando ausentes (célula vazia).
5. **Resolução estrita de tomadores (CT-e / GTV-e / CT-e Simplificado / CT-e OS)**: código explícito no XML nunca é sobrescrito; quando ausente, resolve `0..=3` apenas por correspondência exata de CNPJ/CPF completo entre os participantes físicos (`rem`, `exped`, `receb`, `dest`) e só classifica `Outros (4)` diante de bloco explícito (`toma4`/`tomaTerceiro`/`infCte/toma`), sinalizando `tomador == emitente` fora do Multimodal (`tpServ=4` / `modal=06`, Rejeição 667 do MOC 4.00).
6. **Não aplicar inferências divergentes do XML**: manter estrita a Tabela 4.3.7 da EFD-Contribuições (Natureza da Base de Cálculo somente para CSTs geradores de crédito `50..=56` e `60..=66`) e calcular o valor total do item pela prioridade oficial **`det/vItem` -> fórmula VB01-10 / W16-10** (respeitando `indTot=0` e `VB01-20` para `tpOp=2`), recorrendo a rateio proporcional apenas se o item não possuir componentes suficientes.
7. **Isolamento de modelos e de cancelados no grafo DSU**: documentos cancelados não participam das arestas, e o DSU nunca une chaves de modelos distintos (`57↔57`, `64↔64`, `67↔67`, `55↔55`, `65↔65`), mantendo associações entre modelos diferentes apenas como referências estratificadas e garantindo paridade estrita entre `-r`, `-rb` e `read-xml audit -g`.

---

## Comportamento com Lotes Mistos e `.zip`s Gigantes (10 MB e 50 GB+)

- **Pré-varredura sequencial (`partition_sources_with_xml`):** lê o Central Directory de **um `.zip` por vez** via `pread`/`seek_read`, liberando o índice antes de abrir o próximo `.zip`. Diretórios com centenas de `.zip`s de 10 MB e múltiplos `.zip`s de 50 GB não acumulam índices centrais na RAM.
- **Streaming intra-ZIP e `.zip`s aninhados gigantes:** entradas XML e `.zip`s aninhados até **64 MiB** permanecem em buffers reutilizáveis na RAM; acima de 64 MiB (ex.: `.zip` aninhado de 3+ GB), são drenados em blocos de **8 MiB** para arquivo temporário no diretório de trabalho (evitando `/tmp` *tmpfs* em RAM) e lidos via `PreadFile` / `BufReader`, com remoção automática no `Drop`.
- **Recomendação para múltiplos `.zip`s de 50 GB:** utilize **`-b` (`--buffer`)** (ex.: `read-xml -catrb`), que particiona os registros em 64 *shards* comprimidos (`postcard` + `zstd`, 448 descritores de arquivo no máximo — abaixo do `ulimit -n` padrão) e realiza a saída via *K-way external merge sort*, mantendo o uso de memória limitado.

---

## Base Legal

Em estrita conformidade com a legislação tributária brasileira vigente em **dezembro de 2026**:

- **Lei Complementar nº 87/1996 (Lei Kandir, art. 13, § 1º)** — integra frete, seguro e demais despesas acessórias cobradas do destinatário na base da operação: https://www.planalto.gov.br/ccivil_03/leis/lcp/lcp87.htm
- **Lei nº 10.833/2003 (art. 1º, § 3º, V, "a")** — exclusão dos descontos incondicionais concedidos na nota fiscal: https://www.planalto.gov.br/ccivil_03/leis/2003/lcp10833.htm
- **Decreto nº 7.212/2010 (RIPI, art. 190, § 1º)** — o valor da operação compreende o preço do produto acrescido do frete, do IPI e das demais despesas acessórias cobradas ou debitadas ao comprador: https://www.planalto.gov.br/ccivil_03/_ato2007-2010/2010/decreto/d7212.htm
- **Ajuste SINIEF nº 07/2005 e Ajuste SINIEF nº 09/2007 (CONFAZ)** — instituem NF-e e CT-e (MOC 4.00, Rejeição 667) e vinculam os leiautes às Notas Técnicas do Portal Nacional (**NT 2026.004 v1.02**, **NT 2026.005_SN v1.01** e **NT 2026.008 v1.02**).
- **IN RFB nº 2.229/2024 e NT Conjunta CNPJ Alfanumérico** — suporte completo a CNPJ alfanumérico (`Cnpj`, `Chave`, Módulo 11 `ASCII - 48`) e suporte preventivo a CPF alfanumérico (`Cpf`).
- **RICMS/MT (Decreto nº 2.212/2014, arts. 340 e 341)** e **Convênio SINIEF nº 06/1989 (art. 58-B)** — emissão de CT-e por conta de terceiro/TAC e imutabilidade cadastral do tomador via CC-e.
- **Lei Complementar nº 214/2025**, **Decreto nº 12.955/2026 (alterado até o Decreto nº 13.194/2026)**, **Resolução CGIBS nº 6/2026 (alterada pela Resolução CGIBS nº 23/2026)**, **Ato Conjunto RFB/CGIBS nº 1/2025** e **Ato Técnico Conjunto SUFIS/CGIBS nº 13/2026** — regulamentação de IBS/CBS/IS em transição (mantidos fora de `vProd`, `vItem`, `vTPrest` e `vNF` em 2026): https://www.planalto.gov.br/ccivil_03/leis/lcp/lcp214.htm

---

## Tratamento e Auditoria do Valor da Nota Proporcional (Fidelidade, Casos Extremos e Testes)

O cálculo e a auditoria da coluna **`Valor da Nota Proporcional : NF Item (Todos) SOMA`** são críticos em auditoria fiscal: qualquer aproximação ingênua que "fabrique" números a partir de tags ausentes ou replique o total da nota em itens inválidos distorce bases de cálculo de tributos e mascara inconformidades do XML original.

### 1. Fundamento Jurídico: Por que Acessórios e Descontos Não Criam Base Sozinhos

Pela legislação que rege o documento fiscal eletrônico:

1. **Parcelas acessórias somam-se ao preço da operação (LC nº 87/1996, art. 13, § 1º; Decreto nº 7.212/2010 — RIPI, art. 190, § 1º)** — frete (`vFrete`), seguro (`vSeg`), IPI (`vIPI`), ICMS-ST (`vICMSST`) e outras despesas acessórias (`vOutro`) integram o valor da operação **quando há uma operação principal**, não constituindo valor autônomo quando o preço do item falta.
2. **Descontos incondicionais são subtraendos (Lei nº 10.833/2003, art. 1º, § 3º, V, "a")** — a parcela `- vDesc` da fórmula oficial `VB01-10` / `W16-10` pressupõe uma base positiva ou explícita (`vProd`).
3. **Obrigatoriedade cadastral (Ajuste SINIEF nº 07/2005 / MOC NF-e 4.00)** — `prod/vProd` é obrigatório no grupo `<prod>`. Um item multi-item sem `prod/vProd` e sem `det/vItem` é um **documento não conforme**. O papel de um motor de auditoria não é mascarar a falha avaliando `0 - vDesc + vOutro` (criando base tributável inexistente) nem replicar `ICMSTot/vNF` em cada linha; é **expor a ausência como célula vazia (`None` / `""`)**.
4. **Exceção legítima preservada (item único, `det.len() == 1`)** — quando a NF-e possui apenas 1 item, `ICMSTot/vNF` (ou `total/vNFTot`) representa o valor legal da operação daquele único item. Essa exceção permanece restrita exclusivamente a `!multi_item`.

### 2. Regra de Cálculo e Pipeline no `read-xml`

- **CT-e / GTV-e / CT-e Simplificado / CT-e OS (Item único `1`)**: igual ao valor total da prestação (`<vPrest><vTPrest>`, `<total><vTPrest>` ou soma de `<detGTV><infEspecie><vEspecie>`). Ausente ou tag vazia (`<vTPrest/>`) permanece célula vazia; `0.00` explícito permanece `0.0`.
- **NF-e / NFC-e com 1 item (`det.len() == 1`)**: `Valor Total : NF (Todos) SOMA` e `Valor da Nota Proporcional : NF Item (Todos) SOMA` recebem `vNF` (se declarado), ou o valor próprio do item (`det/vItem` -> `VB01-10`), ou vazio se ambos faltarem.
- **NF-e / NFC-e com múltiplos itens (`det.len() > 1`)**:
  - **Linha sintética `Item 0` (totalizador)**: `Valor Total : NF (Todos) SOMA = vNF` (ou soma dos itens válidos se `vNF` ausente, ou vazio se nenhum total existir), `Valor da Nota Proporcional : NF Item (Todos) SOMA = 0.0` (quando há total conhecido, senão vazio), campos comuns preservados (ou `*DIVERSOS*`) e campos exclusivos de item vazios.
  - **Linhas `1..N`**: `Valor Total : NF (Todos) SOMA = 0.0` (quando há total conhecido, senão vazio) e `Valor da Nota Proporcional : NF Item (Todos) SOMA` calculado na prioridade:
    1. **Gate de existência própria (`nfe_item_tem_valor`)**: o item precisa possuir `det/vItem` ou `prod/vProd` explícitos no XML. Sem ambos, a célula permanece **vazia (`None`)** e o item entra com peso `0.0` na soma de rateio (sem contaminar os demais itens).
    2. **Valor base (`nfe_item_vb01_base`)**: usa `det/vItem`; se ausente, exige `vProd` declarado e compõe `VB01-10` / `W16-10` (respeitando `indTot=0`, `veicProd/tpOp=2` da regra `VB01-20` e `indDeduzDeson=1`, mantendo `IBS`/`CBS`/`IS` fora em 2026).

3. **Ajuste a `vNF` (`nfe_chunk_proportional_values`)**: se `|Soma(base) - vNF| <= R$ 0,02` (tolerância de arredondamento), mantém o valor exato de cada item válido; se `> R$ 0,02`, aplica rateio proporcional `base * (vNF / Soma(base))` somente entre itens que possuem valor próprio. Sem soma de bases positiva, o valor próprio de cada item é preservado (zero real permanece `0.0`) e `vNF` nunca é replicado por item.

### 3. Exemplos Didáticos (Dados Fictícios)

#### Exemplo 1 — Caso Normal: Composição `VB01-10` e `det/vItem` com `Item 0`

Uma NF-e multi-item (`vNF = R$ 1.138,00`) possui:
- **Item 1**: `vProd = 1.000,00`, `vDesc = 20,00`, `vFrete = 50,00`, `vOutro = 10,00`, `vIPI = 60,00`, `IBSCBS/IS` destacados em 2026 (não somam) -> `VB01-10 = 1.000 - 20 + 50 + 10 + 60 = 1.100,00`.
- **Item 2**: `vProd = 38,00` e `<vItem>38.00</vItem>` explícito -> usa `38,00`.
- **Item 3**: `vProd = 250,00` com `indTot = 0` (brinde que não compõe o total da nota) -> `0,00` real.

| Linha | `Número do Item` | `Valor Total : NF (Todos) SOMA` | `Valor da Nota Proporcional : NF Item (Todos) SOMA` | Regra aplicada |
| :--- | :---: | :---: | :---: | :--- |
| Totalizador | `0` | `1138.0` | `0.0` | `vNF` na linha `0`; proporcional zerado |
| Item 1 | `1` | `0.0` | `1100.0` | Fórmula `VB01-10`/`W16-10` (`IBS`/`CBS`/`IS` excluídos) |
| Item 2 | `2` | `0.0` | `38.0` | Prioridade oficial `det/vItem` |
| Item 3 | `3` | `0.0` | `0.0` | `vProd` existe, `indTot=0` zera contribuição |

#### Exemplo 2 — Caso Extremo: Item Sem `vProd`/`det/vItem`, Mas Com Acessórios (`vOutro`/`vDesc`)

Considere uma NF-e não conforme (`vNF = R$ 100,00`) com 2 itens:
- **Item 1**: `vProd = 100,00`.
- **Item 2**: **sem** `<vProd>` e **sem** `<vItem>`, porém com `<vDesc>5.00</vDesc>` e `<vOutro>8.00</vOutro>`.

Se um parser ingênuo avaliasse `0 - 0 + 8.00 = 8.00` (ou `100.0 + 8.0 = 108.0` no denominador do rateio), inventaria **`7,41`** para o Item 2 e distorceria o Item 1 para **`92,59`**. O `read-xml` isola o item sem base própria:

| Linha | `Número do Item` | `Valor Total : NF (Todos) SOMA` | `Valor da Nota Proporcional : NF Item (Todos) SOMA` | Resultado em `read-xml` e `read-xml audit` |
| :--- | :---: | :---: | :---: | :--- |
| Totalizador | `0` | `100.0` | `0.0` | Exige linha `0` no layout Receita (`NFe.item0_ausente_csv` se faltar) |
| Item 1 | `1` | `0.0` | `100.0` | Sem contaminação no rateio (`100.0`, nunca `92.59`) |
| Item 2 | `2` | `0.0` | *(célula vazia)* | Ausência preservada; auditoria reprova se houver `7.41` ou `0.00` |

#### Exemplo 3 — Os Três Estados na Prática (`<vProd/>` vazio vs. `<vProd>0.00</vProd>` vs. `<vNF>` ausente)

| Cenário XML | CSV gerado (`-r` e `-rb`) | Validação do `read-xml audit` |
| :--- | :--- | :--- |
| `<vProd/>` ou tag ausente (multi-item, mesmo com `vOutro=12.00`) | Célula vazia `""` | Aceita apenas `""`; **reprova** `0.00` ou valor inventado |
| `<vProd>0.00</vProd>` explícito | `0.0` (zero real) | Aceita `0.00`; **reprova** célula vazia `""` |
| Multi-item sem `<vNF>` e sem `<vProd>`/`<vItem>` em nenhum item | `Item 0` e itens `1..N` com `""` em `Valor Total` e `Valor Prop.` | Aceita apenas `""`; **reprova** `0.00` fabricado |
| Multi-item sem `<vNF>`, com `<vProd>` `100.00` e `50.00` | `Item 0` soma `150.0` / `0.0`; itens `0.0` / `100.0` e `50.0` | Aceita soma fiel dos itens válidos |
| Item único (`det.len() == 1`) sem `vProd` e com `vNF = 50.00` | `Item 1`: `50.0` / `50.0` | Exceção legal preservada (`vNF` = valor da operação única) |
| Item único (`det.len() == 1`) sem `vProd` e sem `vNF` | `Item 1`: `""` / `""` | Aceita apenas `""`; **reprova** `0.00` |

### 4. Blindagem por Testes Automatizados e de Regressão

A exatidão, precisão, paridade (`-catr` vs `-catrb`) e alinhamento com o `read-xml audit` são garantidos continuamente pelas suítes:

- **`tests/valor_proporcional_fidelidade.rs`** — testa 11 notas fiscais cobrindo todos os cenários: item sem `vProd` com acessórios (`vOutro`/`vDesc`/`vFrete`), distinção dos 3 estados (`<vProd/>` vs `0.00` vs ausente), ausência de `<vNF>` (com e sem `vProd`), item único (com `vNF`, sem `vNF` e `0.00`), rateio `> R$ 0,02` sem contaminação, tolerância `<= R$ 0,02` sem rescaling, nota totalmente zerada (`0.00`), adulterações detectadas pelo `read-xml audit`, processamento em lote de **1.000 itens** e paridade byte a byte entre `-catr` e `-catrb`.
- **`tests/valor_proporcional_ausente.rs`** — verifica obrigatoriedade da linha `Item 0`, `Valor Total SOMA = 0.0` nos itens `1..N` e detecção de CSVs adulterados pelo motor de auditoria.
- **`tests/legislacao_nov_2026.rs`** — valida `W16-10`/`VB01-10`, `indTot=0`, `VB01-20` (`veicProd/tpOp=2`), dedução condicional `indDeduzDeson=1`, `PISST`/`COFINSST` (`indSoma=1`) e exclusão de `IBS`/`CBS`/`IS` da base em 2026.
- **`src/export/receita.rs` (`tests_receita`)** — testes unitários para `nfe_item_vb01_base`, `nfe_chunk_proportional_values`, `colapsar`, `ICMS61`, `ICMSOutraUF` e arredondamento monetário.

## Instalação

Pré-requisito: Rust toolchain (`rust-version = "1.100"`, edição 2024).

```bash
git clone https://github.com/claudiofsr/read_xml.git
cd read_xml
cargo build --release
cargo install --path=.
```

---

## Uso e Subcomandos

### 1. Extração e Exportação (`read-xml [OPTIONS]`)

| Opção | Descrição |
| :--- | :--- |
| `--amostragem <N>` | Retém no máximo N documentos fiscais por tipo durante a extração XML (streaming) |
| `--maiores <X>` | Com `--amostragem`: retém X documentos com os maiores valores |
| `--random <Y>` | Com `--amostragem`: retém Y documentos aleatórios uniformemente |
| `--seed <SEED>` | Com `--amostragem`: semente determinística para reprodutibilidade |
| `-p, --path <PATH>` | Arquivo `.zip`/`.xml` ou diretório (padrão: busca recursiva em `.`) |
| `-m, --max_depth <N>` | Profundidade máxima na busca recursiva |
| `-c, --csv` | Gera arquivos CSV (`;` por padrão) |
| `-d, --delimiter <DELIM>` | Delimitador CSV (ou `DELIMITER_CSV`; padrão: `;`) |
| `-a, --avoid` | Evita gerar planilhas `.xlsx` |
| `--memory-mode <MODE>` | Modo de memória do Excel: `constant`, `low` (padrão) ou `memory` |
| `-b, --buffer` | Execução *out-of-core* em disco para lotes gigantes (50 GB+ ZIPs, milhões de XMLs) |
| `--dv-chaves[=true|false]` | Verifica dígitos verificadores das chaves de acesso (padrão: `true`) |
| `--dv-cnpjs[=true|false]` | Verifica dígitos verificadores dos CNPJs (padrão: `true`) |
| `--dv-cpfs[=true|false]` | Verifica dígitos verificadores dos CPFs (padrão: `true`) |
| `--sem-dv` | Desativa todas as verificações de dígito verificador (chaves, CNPJs e CPFs) |
| `-r, --receita` | Converte saída de CT-e e NF-e para o layout de 56 colunas |
| `-f, --filtro <ARQUIVO>` | Filtra documentos pelas chaves de 44 caracteres (numéricas ou alfanuméricas) |
| `--diversos` | Com `-r`: usa `*DIVERSOS*` em CT-es com 2+ NF-es vinculadas |
| `--collapse-spaces` | Colapsa dois ou mais espaços consecutivos em um único espaço |
| `-k, --keep-escapes` | Mantém sequências literais (`\n`, `\r`, `\t`) intactas |
| `-i, --itens <ITENS>` | Quantidade máxima de itens NCM/Tomador consolidados (padrão: `100`) |
| `-l, --linhas <LINHAS>` | Gera `.txt` particionados (`nfes-00001.txt`, `ctes-00001.txt`) com até N chaves (`>= 900`) |
| `-e, --exibir-chaves-nao-encontradas` | Exibe chaves referenciadas ausentes; com `--filtro`, lista ausentes em `stdout` |
| `--exibir-correlacoes` | Exibe o mapa detalhado de correlações CT-e ↔ NF-e |
| `-C, --check` | Verifica tags XML não mapeadas diretamente nos `.zip`s e `.xml`s soltos |
| `-s, --structure <XML>` | Infere e imprime struct Rust compatível com `serde` |
| `-n, --nodes <XML>` | Lista todos os caminhos e nós de um arquivo XML |
| `-t, --time` | Exibe o tempo total de execução no `stderr` |
| `-X, --exemplos` | Exibe exemplos típicos e completos de uso |

### 2. Auditoria Nativa (`read-xml audit`)

Compara o CSV gerado diretamente contra o XML original (dentro dos `.zip`s ou soltos), validando todos os campos fiscais, cálculo `VB01-10`, CSTs RFB, os 3 estados do Mandamento 02 (`∅`, `∅ (tag vazia)`, `0.00`), entidades XML (`&amp;`, `&lt;`, etc.) e o grafo DSU de correlações transitivas de CT-e (exigindo fidelidade estrita: ausência no XML corresponde a célula vazia no CSV, nunca `0.0` ou `<N/D>`). Os modos `--mostrar-xml`, `--mostrar-xml-completo` e `--inspecionar-xml` exibem o XML **indentado** com 2 espaços por nível preservando declaração, namespaces, atributos e entidades.

| Opção / Subcomando | Descrição |
| :--- | :--- |
| `chave`, `amostra`, `grafo` | Subcomandos explícitos (ou use diretamente `read-xml audit [OPÇÕES]`) |
| `-k, --key <CHAVE>` | Chave fiscal de 44 dígitos ou alfanuméricos (repetível) |
| `-c, --csv <CAMINHO>` | Arquivo `.csv` ou diretório com `documentos_fiscais-nfes.csv` / `-ctes.csv` (padrão: `.`) |
| `-x, --xml <CAMINHO>` | Arquivo `.zip`/`.xml` ou diretório recursivo de XMLs (aliases: `-d`, `--dir`; repetível) |
| `-a, --amostra <N>` | Quantidade de documentos aleatórios ou estratificados a auditar (alias: `-n`) |
| `-g, --grafo` / `--sem-grafo` | Força auditoria do grafo DSU de CT-es / desativa construção do grafo |
| `-s, --seed <SEED>` | Semente determinística para a amostragem (padrão: `0`) |
| `-z, --min-itens <Z>` | NF-e: sorteia apenas notas com ao menos `Z` itens |
| `-p, --porcentagem <PCT>` | Reserva `%` das vagas da amostra às NF-es com mais itens |
| `-t, --tipo <nfe|cte>` | Filtra o tipo documental e orienta a detecção automática de CSV |
| `--mostrar-xml` | Exibe blocos XML originais indentados (`<det>`, `<total>`, `<ide>`, `<imp>`, etc.) |
| `--mostrar-xml-completo` | Exibe o documento XML original completo decodificado e indentado (alias: `--xml-completo`) |
| `--inspecionar-xml` | Localiza e exibe o XML original indentado da(s) chave(s) sem exigir CSV |
| `--so-divergentes` | Exibe apenas documentos/itens divergentes com suas tags XML (alias: `--conflitantes`) |
| `--primeiro-divergente` | Exibe apenas o primeiro documento XML divergente encontrado e interrompe |
| `--salvar-divergencias <ARQ>` | Grava as chaves divergentes em arquivo texto (uma por linha, sem aspas) |
| `--resumo-colunas` | Exibe ranking das colunas com maior número de divergências |
| `--collapse-spaces` / `--strict-spaces` | Controla tolerância a múltiplos espaços consecutivos |
| `-q, --quiet` / `--fail-fast` | Saída compacta / interrompe na primeira divergência |
| `-X, --exemplos` | Exibe exemplos típicos e completos de uso da auditoria |

### Exemplos Práticos (com chaves fictícias)

```bash
# Extrair diretórios mistos (10 MB e 50 GB+ ZIPs) em modo out-of-core no layout de 56 colunas
read-xml -catrb --collapse-spaces

# Filtrar apenas chaves de um arquivo texto e salvar as ausentes em arquivo reutilizável
read-xml -catrb -f chaves.txt -e > chaves_nao_encontradas.txt

# Amostragem estratificada em streaming (100 docs: 30 maiores + 70 aleatórios com seed fixa)
read-xml -catr --amostragem 100 --maiores 30 --seed 1973

# Auditar uma chave específica informando diretórios de CSV e XML (ou sintaxe `csv ... xml ...`)
read-xml -t audit -k 35260111111111000191550010000001231000000123 -c pasta_csv/ -x pasta_xml/
read-xml audit chave 35260111111111000191550010000001231000000123 csv pasta_csv/ xml pasta_xml/

# Exibir o XML original completo indentado de uma chave sem precisar de CSV
read-xml audit -k 35260111111111000191550010000001231000000123 -x pasta_xml/ --inspecionar-xml

# Auditar amostra de 200 NF-es (>= 20 itens), parando no 1º divergente e exibindo seu XML
read-xml audit -a 200 -s 12345 -z 20 -t nfe -c pasta_csv/ -x pasta_xml/ --primeiro-divergente

# Auditar grafo DSU de CT-es e salvar eventuais chaves divergentes + ranking de colunas
read-xml audit -g -a 50 -s 1973 -c pasta_csv/ -x pasta_xml/ --so-divergentes --resumo-colunas --salvar-divergencias divergentes.txt
```

---

## Arquitetura do Projeto

```text
read_xml/
├── .cargo/
│   └── config.toml                          # Configuracao Cargo (RUST_BACKTRACE=1)
├── .gitignore                               # Regras de exclusao de artefatos locais/temporarios
├── Cargo.toml                               # Manifesto da crate, dependencias e perfil release
├── LICENSE_MIT                              # Licenca MIT atribuida ao autor de rust_xlsxwriter
├── README.md                                # Documentacao principal, base legal e guia de uso
├── run_examples.sh                          # Executor auxiliar dos exemplos do rust_xlsxwriter
├── benches/
│   └── uniques.rs                           # Benchmark Criterion das estrategias de deduplicacao
├── scripts/
│   ├── atualizar_cfop.py                    # Gera src/export/cfop.rs a partir da planilha IT 2023.002
│   ├── atualizar_ncm.py                     # Baixa JSON Siscomex e gera src/export/ncm.rs hierarquico
│   ├── auditar-chave.py                     # Auditoria externa Python XML x CSV com grafo DSU independente
│   ├── auditar-tabelas-oficiais.py          # Audita tabelas locais (NCM/CFOP/CST/Nat) contra fontes oficiais
│   ├── auditar-valor-proporcional.py        # Compara XML (VB01-10) vs ContAgil vs read-xml nos casos complexos
│   ├── comparar-receita.py                  # Compara amostras de CSVs da Receita Federal vs read-xml -r
│   ├── gerar_validacao.py                   # Autogera src/xml_validation.rs e varre tags nao mapeadas
│   └── verificar-chave.py                   # Auditoria tripla estratificada (XML vs ContAgil vs read-xml)
├── tests/
│   ├── audit_cli.rs                         # Integracao da CLI de auditoria (`read-xml audit`) e paridade DSU
│   ├── chaves_nao_encontradas_estratificadas.rs # Regressao `-e` para modelos 55/65/57/64/67 (-catr vs -catrb)
│   ├── clean_escapes.rs                     # Limpeza de escapes literais, `--keep-escapes` e `--collapse-spaces`
│   ├── cli_elapsed_time_stderr.rs           # Garante `-t` no stderr e stdout puro para `--filtro -e`
│   ├── dv_verification.rs                   # Verificacao nao destrutiva de DVs, paridade -b e --sem-dv
│   ├── extremos.rs                          # Casos extremos transversais (chaves, ZIP aninhado, Windows-1252, etc.)
│   ├── graph_components.rs                  # Testes do grafo DSU compacto e separacao estrita por modelo
│   ├── legislacao_nov_2026.rs               # Conformidade legal 2026 (W16-10, indTot=0, tpOp=2, RTC, EFD 4.3.7)
│   ├── out_of_core_diversos.rs              # Paridade memoria vs `-b` com `--diversos` e chaves sem aspas
│   ├── partition_sources_sequential.rs      # Contrato sequencial do Central Directory e paridade XML solto
│   ├── valor_proporcional_ausente.rs        # Exposicao de ausencia sem vProd/vItem e obrigatoriedade de Item 0
│   └── valor_proporcional_fidelidade.rs     # Suite completa (11 notas + lote 1.000 itens) de fidelidade VB01-10
└── src/
    ├── main.rs                              # Ponto de entrada CLI (ExitCode) e configuracao de threads Rayon
    ├── lib.rs                               # Fachada publica da biblioteca e re-exportacoes
    ├── error.rs                             # Enum tipado de erros (`XmlParserError` / `XmlParserResult`)
    ├── xml_validation.rs                    # Varredura SAX streaming para auditoria de tags (`-C`)
    ├── example_iso_8859_1.rs                # Testes unitarios de leitura e fallback ISO-8859-1
    ├── example_utf8.rs                      # Testes unitarios de desserializacao UTF-8
    ├── example_windows_1252.rs              # Testes unitarios de leitura e fallback Windows-1252
    ├── audit/
    │   ├── mod.rs                           # Despacho `read-xml audit`, amostragem estratificada e relatorios
    │   ├── index.rs                         # Indexacao pelo Central Directory de `.zip` e `.xml` soltos
    │   ├── dsu.rs                           # Grafo DSU independente por modelo para validar correlacoes
    │   └── compare.rs                       # Comparacao estrita (Mandamento 02), CSTs e XML indentado
    ├── cli/
    │   ├── mod.rs                           # Re-exportacao dos modulos da CLI
    │   ├── args.rs                          # Definicao de flags e subcomandos (`clap`)
    │   ├── nodes.rs                         # Listagem de nos e caminhos XML (`-n`)
    │   └── progress.rs                      # Barras de progresso multi-thread (`indicatif`)
    ├── core/
    │   ├── mod.rs                           # Re-exportacao dos modulos de dominio fiscal
    │   ├── aggregations.rs                  # Consolidacao analitica por NCM e Tomador
    │   ├── chave.rs                         # `Chave` em pilha (44 bytes, DV Mod 11, CNPJ alfanumerico)
    │   ├── cnpj.rs                          # `Cnpj` alfanumerico em pilha (IN RFB 2.229/2024)
    │   ├── colecao_fiscal.rs                # Repositorio unificado (`ColecaoFiscal`) e ordenacao contabil
    │   ├── cpf.rs                           # `Cpf` em pilha com validacao DV e formatacao
    │   ├── dv_check.rs                      # Verificacao nao destrutiva de DV (Chave, CNPJ, CPF)
    │   ├── event.rs                         # Vinculacao de eventos e cancelamentos homologados
    │   ├── graph.rs                         # DSU compacto estratificado por `ModeloDoc` (`O(V)`)
    │   ├── information.rs                   # Enum `Information` e despacho por tag raiz XML
    │   ├── key_filter.rs                    # Filtro de chaves de 44 caracteres (`-f`) e relatorio `-e`
    │   ├── modelo.rs                        # Catalogo oficial `ModeloDoc` (Tabela 4.1.1 SPED / DF-e)
    │   └── sampling.rs                      # Amostragem estratificada em streaming (`--amostragem`)
    ├── export/
    │   ├── mod.rs                           # Re-exportacao dos exportadores e tabelas fiscais
    │   ├── cfop.rs                          # Tabela oficial CONFAZ / IT 2023.002 de CFOP
    │   ├── cst.rs                           # Tabela oficial 4.3.3/4.3.4 de CST PIS/COFINS
    │   ├── csv.rs                           # Gravador CSV em lote e streaming
    │   ├── natureza.rs                      # Tabela 4.3.7 e CFOPs geradores de credito (EFD)
    │   ├── ncm.rs                           # Tabela oficial Siscomex/RFB de NCM hierarquico
    │   ├── receita.rs                       # Conversao para layout de 56 colunas (`DocsFiscais`)
    │   └── excel/
    │       ├── mod.rs                       # Re-exportacao dos componentes de planilha Excel
    │       ├── writer.rs                    # Geracao de arquivos XLSX, tabelas e chunks (`rust_xlsxwriter`)
    │       ├── format.rs                    # Formatos de celulas, fontes e aplicacao via RegexSet
    │       ├── memory_mode.rs               # Estrategias de memoria Excel (`constant`, `low`, `memory`)
    │       ├── auto_fit.rs                  # Calculo paralelo de largura de colunas com metricas Excel
    │       └── overflow_guard.rs            # Bloqueio de transbordamento visual em passagem unica (zero-alloc)
    ├── pipeline/
    │   ├── mod.rs                           # Fachada do pipeline, contadores e resumo de arquivos gerados
    │   ├── memory.rs                        # Motor em memoria RAM com paralelismo Rayon
    │   ├── out_of_core.rs                   # Motor em disco (`-b`) com 64 shards e K-way merge sort
    │   ├── spill_codec.rs                   # Serializacao binaria `postcard` + `zstd` e heap merge
    │   └── zip_source.rs                    # Streaming paralelo intra-ZIP via `pread` e spill > 64 MiB
    ├── utils/
    │   ├── mod.rs                           # Re-exportacao de utilitarios
    │   ├── common.rs                        # Caminhos, datas, tolerancia `f64` e geracao de structs (`-s`)
    │   ├── group_by_hashmap.rs              # Agrupamento paralelo `GroupByHashMapExt` via Rayon
    │   ├── regex.rs                         # Regex/RegexSet estaticos e `column_format_key`
    │   ├── traits.rs                        # Deteccao de encoding XML, sanitizacao e extensoes `OptExt`
    │   └── unique_with_cows.rs              # Deduplicacao deterministica e variantes `Cow`
    └── xml_structs/
        ├── mod.rs                           # Re-exportacao dos schemas XML
        ├── agente.rs                        # Participantes (`emit`, `dest`, `rem`, `exped`, `receb`, `toma`)
        ├── assinaturas.rs                   # Bloco de assinatura digital XMLDSig
        ├── aut_xml.rs                       # Autorizados `<autXML>`, protocolos `<infProt>` e `<infRespTec>`
        ├── cancelamento.rs                  # Estruturas base de cancelamento homologado
        ├── cancelamento_cte.rs              # Cancelamento legado de CT-e (`procCancCTe`)
        ├── cancelamento_nfe.rs              # Cancelamento legado de NF-e (`procCancNFe`)
        ├── cobranca.rs                      # Grupo `<cobr>` (faturas `<fat>` e duplicatas `<dup>`)
        ├── cte.rs                           # CT-e 3.00/4.00, GTV-e (64), CTeSimp (57) e CTeOS (67)
        ├── cte_detalhamento.rs              # Modais (rodo, aereo, aquav, ferrov, multi) e `<infDoc>`
        ├── cte_evento.rs                    # Eventos de CT-e (CC-e, cancelamento, redespacho, CE, etc.)
        ├── efinanceira.rs                   # SPED e-Financeira (`evtMovOpFin`, anual e lotes)
        ├── endereco.rs                      # Enderecos higienizados de agentes fiscais
        ├── entrega.rs                       # Locais de entrega/coleta e agendamentos
        ├── impostos.rs                      # ICMS (incl. mono/61), IPI, ISS, PIS, COFINS, II e IBS/CBS/IS
        ├── integrated_dev_env.rs            # Bloco `<ide>` (identificacao, `NFref`, tomador, `pagAnt`)
        ├── nfe.rs                           # NF-e/NFC-e (`nfeProc`/`NFe`), calculo VB01-10 e `det/vItem`
        ├── nfe_detalhamento.rs              # Produtos, DI, exportacao, combustiveis, veiculos e `<transp>`
        ├── nfe_evento.rs                    # Eventos de NF-e (cancelamento, CC-e, prorrogacao, passagem)
        ├── pagamento.rs                     # Pagamentos (`<pag>`, `<detPag>`, `<card>`)
        ├── ret_evento.rs                    # Retorno de registro de eventos (`<retEvento>`)
        └── tomador.rs                       # `CodigoTomador` tipado e resolucao estrita (art. 340 ANTT)
```

---

## Scripts Auxiliares (`scripts/` e raiz)

| Script | Utilidade | Exemplo de uso |
| :--- | :--- | :--- |
| **`scripts/gerar_validacao.py`** | Le as structs de `src/xml_structs/*.rs`, regenera `src/xml_validation.rs` (formatado com `rustfmt`) e, com `-p`, inspeciona `.zip`/`.xml` em streaming SAX apontando tags nao mapeadas com sugestao de campo Rust. | `./scripts/gerar_validacao.py --check` |
| **`scripts/atualizar_cfop.py`** | Atualiza `src/export/cfop.rs` exclusivamente a partir da planilha oficial do Portal Nacional da NF-e (IT 2023.002, coluna `TITULO`) ou de CSV exportado dela, gerando tabela ordenada para busca binaria e testes de regressao. | `./scripts/atualizar_cfop.py --xlsx scripts/Tabela_CFOP.xlsx` |
| **`scripts/atualizar_ncm.py`** | Baixa o JSON oficial vigente do Portal Unico Siscomex / Classif (ou le `--json` local) e gera `src/export/ncm.rs` com descricoes hierarquicas concatenadas no padrao da Receita Federal. | `./scripts/atualizar_ncm.py` |
| **`scripts/auditar-tabelas-oficiais.py`** | Audita as tabelas locais (`ncm.rs`, `cfop.rs`, `cst.rs`, `natureza.rs`) contra as fontes oficiais (Siscomex, CONFAZ, EFD-Contribuicoes) e mede o impacto divergente em CSVs do layout Receita. Modo fail-safe (`SKIP` se offline). | `./scripts/auditar-tabelas-oficiais.py --offline` |
| **`scripts/auditar-chave.py`** | Auditoria externa independente em Python (`XML` dentro de `.zip`/soltos x `CSV`): constroi grafo DSU proprio para validar correlacoes transitivas de CT-e, `VB01-10`/`W16-10` e descricoes de CST. | `./scripts/auditar-chave.py -n 20 -s 1973 documentos_fiscais-nfes.csv` |
| **`scripts/verificar-chave.py`** | Auditoria tripla lado a lado (**XML original vs ContAgil/RFB vs `read-xml`**) com amostragem estratificada por quantidade de itens e emitentes distintos, sem descomprimir os `.zip`s na indexacao. | `./scripts/verificar-chave.py -r Ref-NFe.csv -g documentos_fiscais-nfes.csv -n 30 -d` |
| **`scripts/comparar-receita.py`** | Compara CSVs de referencia da Receita Federal contra os CSVs gerados pelo `read-xml -r`, ordenando por `(Chave, NumeroItem)` e reportando divergencias por coluna (com `--save-dir` para `diff -u`). | `./scripts/comparar-receita.py Ref-CTe.csv documentos_fiscais-ctes.csv -n 500` |
| **`scripts/auditar-valor-proporcional.py`** | Seleciona ate `K` NF-es e CT-es reais com maior variedade de tags acessorias (`vDesc`, `vFrete`, `vOutro`, `vIPI`, `vICMSST`, `det/vItem`, `ICMS60`, `ICMSOutraUF`, `toma4`) e exibe comparativo detalhado XML vs ContAgil vs `read-xml`. | `./scripts/auditar-valor-proporcional.py --nfe-receita Ref-NFe.csv --nfe-gerado documentos_fiscais-nfes.csv -k 5` |
| **`run_examples.sh`** | Utilitario de desenvolvimento que percorre e executa os exemplos da crate `rust_xlsxwriter` no cache local do Cargo para testar recursos da biblioteca de planilhas. | `./run_examples.sh` |

---

## Auditoria, Tabelas Oficiais e Testes

```bash
# Verificar sincronismo entre structs XML e validador (-C)
./scripts/gerar_validacao.py --check

# Formatação, lint estrito e suíte completa de testes
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

---

## Licença

Distribuído sob a licença **BSD-3-Clause**. Consulte os arquivos de licença no repositório para mais detalhes.
