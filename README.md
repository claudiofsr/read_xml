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

## Base Legal e Cálculo do Valor da Nota Proporcional

Em estrita conformidade com a legislação tributária brasileira vigente em **dezembro de 2026**:

- **Lei Complementar nº 87/1996 (Lei Kandir, art. 13, § 1º)** — integra frete, seguro e demais despesas acessórias cobradas do destinatário na base da operação: https://www.planalto.gov.br/ccivil_03/leis/lcp/lcp87.htm
- **Lei nº 10.833/2003 (art. 1º, § 3º, V, "a")** — exclusão dos descontos incondicionais concedidos na nota fiscal: https://www.planalto.gov.br/ccivil_03/leis/2003/lcp10833.htm
- **Decreto nº 7.212/2010 (RIPI, art. 190, § 1º)** — o valor da operação compreende o preço do produto acrescido do frete, do IPI e das demais despesas acessórias cobradas ou debitadas ao comprador: https://www.planalto.gov.br/ccivil_03/_ato2007-2010/2010/decreto/d7212.htm
- **Ajuste SINIEF nº 07/2005 e Ajuste SINIEF nº 09/2007 (CONFAZ)** — instituem NF-e e CT-e (MOC 4.00, Rejeição 667) e vinculam os leiautes às Notas Técnicas do Portal Nacional (**NT 2026.004 v1.02**, **NT 2026.005_SN v1.01** e **NT 2026.008 v1.02**).
- **IN RFB nº 2.229/2024 e NT Conjunta CNPJ Alfanumérico** — suporte completo a CNPJ alfanumérico (`Cnpj`, `Chave`, Módulo 11 `ASCII - 48`) e suporte preventivo a CPF alfanumérico (`Cpf`).
- **RICMS/MT (Decreto nº 2.212/2014, arts. 340 e 341)** e **Convênio SINIEF nº 06/1989 (art. 58-B)** — emissão de CT-e por conta de terceiro/TAC e imutabilidade cadastral do tomador via CC-e.
- **Lei Complementar nº 214/2025**, **Decreto nº 12.955/2026 (alterado até o Decreto nº 13.194/2026)**, **Resolução CGIBS nº 6/2026 (alterada pela Resolução CGIBS nº 23/2026)**, **Ato Conjunto RFB/CGIBS nº 1/2025** e **Ato Técnico Conjunto SUFIS/CGIBS nº 13/2026** — regulamentação de IBS/CBS/IS em transição (mantidos fora de `vProd`, `vItem`, `vTPrest` e `vNF` em 2026): https://www.planalto.gov.br/ccivil_03/leis/lcp/lcp214.htm

### Fórmula Didática do `Valor da Nota Proporcional : NF Item (Todos) SOMA`

- **CT-e / GTV-e / CT-e Simplificado / CT-e OS (Item único `1`)**: igual ao valor total da prestação (`<vPrest><vTPrest>`, `<total><vTPrest>` ou soma de `<detGTV><infEspecie><vEspecie>`).
- **NF-e / NFC-e com 1 único item (`det.len() == 1`)**: igual ao valor total da nota (`<ICMSTot><vNF>` ou `<total><vNFTot>`).
- **NF-e / NFC-e com múltiplos itens (`det.len() > 1`)**:
  - **Linha sintética `Item 0` (totalizador)**: `Valor Total : NF (Todos) SOMA = vNF`, `Valor da Nota Proporcional : NF Item (Todos) SOMA = 0.00`, campos comuns idênticos preservados (ou `*DIVERSOS*` quando distintos entre itens) e valores monetários/tributários exclusivos de item mantidos ausentes (célula vazia).
  - **Linhas dos itens `1..N`**: `Valor Total : NF (Todos) SOMA = 0.00` e `Valor da Nota Proporcional : NF Item (Todos) SOMA` pela prioridade **`det/vItem` -> fórmula `VB01-10`/`W16-10` -> rateio proporcional a `vNF`** (quando `|Soma(vItem) - vNF| > R$ 0,02`).

---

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
├── scripts/                          # Scripts auxiliares de auditoria e tabelas oficiais
├── tests/                            # Testes de integração e regressão (dados fictícios)
└── src/
    ├── main.rs                       # Ponto de entrada (ExitCode) e despacho CLI
    ├── lib.rs                        # Fachada pública da biblioteca
    ├── error.rs                      # Definição tipada de erros (XmlParserError)
    ├── xml_validation.rs             # Varredura SAX para auditoria de tags (-C)
    ├── audit/                        # Motor nativo de auditoria XML x CSV (`read-xml audit`)
    │   ├── mod.rs                    # Subcomandos, amostragem estratificada e execução Rayon
    │   ├── index.rs                  # Indexação pelo Central Directory dos .zip e .xml soltos
    │   ├── dsu.rs                    # Grafo DSU independente por modelo (for_each_xml_input + Mutex)
    │   └── compare.rs                # Comparação estrita (Mandamento 02), CSTs e dump XML indentado
    ├── cli/                          # Argumentos (clap), barras de progresso e nós
    ├── core/                         # Domínio fiscal (`Chave`, `Cnpj`, `Cpf`, `ModeloDoc`, DSU, eventos, amostragem)
    ├── pipeline/                     # Motores in-memory e out-of-core (zstd + postcard + k-way merge)
    ├── export/                       # Exportadores CSV/XLSX, layout 56 colunas e tabelas oficiais
    ├── utils/                        # Encodings, sanitização, normalização e regex
    └── xml_structs/                  # Schemas Serde (NF-e, CT-e, GTV-e, CTeSimp, CTeOS, tomador, Eventos, e-Financeira)
```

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
