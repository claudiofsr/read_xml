# `read-xml`

Motor de alta performance em Rust para leitura recursiva em streaming de documentos fiscais eletrônicos brasileiros (**NF-e**, **NFC-e**, **CT-e**, **GTV-e**, **CT-e Simplificado**, **CT-e OS**, **Eventos/Cancelamentos** e **e-Financeira**) diretamente dentro de arquivos `.zip` (inclusive `.zip` aninhados) e de arquivos `.xml` já descompactados, com correlação transitiva via grafo (`DSU` / *Union-Find*), exportação para **XLSX** / **CSV** (incluindo o layout de 56 colunas compatível com a Receita Federal), amostragem estratificada em streaming, auditoria de schemas (`-C`) e modo *out-of-core* (`-b`).

---

## Princípios de Fidelidade ao XML

Os arquivos `.xml` autorizados são tratados como a **única fonte da verdade**:

1. **Reter informações existentes no XML**: extrair integralmente valores, tributos, despesas acessórias (`vOutro`), `det/vItem`, `ICMS60` (CT-e), `ICMS61` (monofásico), `ICMSOutraUF`, `clEnq`, `vICMSSTDeson` e metadados fiscais conforme o documento original.
2. **Não omitir dados existentes no XML**: preservar dados de remetente, destinatário, tomador, percurso, observações (`xObs` / `infAdic`) e chaves correlacionadas (CT-es e NF-es).
3. **Não sobrescrever campos cadastrais**: preservar nomes (`xNome`) e municípios (`xMun`) originais do XML, aplicando votação canônica apenas como *fallback* quando ausentes (`<N/D>`).
4. **Não aplicar inferências divergentes do XML**: manter estrita a Tabela 4.3.7 da EFD-Contribuições (Natureza da Base de Cálculo somente para CSTs geradores de crédito `50..=56` e `60..=66`) e calcular o valor total do item pela prioridade oficial **`det/vItem` -> fórmula VB01-10 / W16-10** (respeitando `indTot=0` e `VB01-20` para `tpOp=2`), recorrendo a rateio proporcional apenas se o item não possuir componentes suficientes.

---

## Base Legal e Cálculo do Valor da Nota Proporcional

Em estrita conformidade com a legislação tributária brasileira vigente em **dezembro de 2026**:

- **Lei Complementar nº 87/1996 (Lei Kandir, art. 13, § 1º)** — integra frete, seguro e demais despesas acessórias cobradas do destinatário na base da operação: https://www.planalto.gov.br/ccivil_03/leis/lcp/lcp87.htm
- **Lei nº 10.833/2003 (art. 1º, § 3º, V, "a")** — exclusão dos descontos incondicionais concedidos na nota fiscal: https://www.planalto.gov.br/ccivil_03/leis/2003/l10.833.htm
- **Decreto nº 7.212/2010 (RIPI, art. 190, § 1º)** — o valor da operação compreende o preço do produto acrescido do frete, do IPI e das demais despesas acessórias cobradas ou debitadas ao comprador: https://www.planalto.gov.br/ccivil_03/_ato2007-2010/2010/decreto/d7212.htm
- **Ajuste SINIEF nº 07/2005 (CONFAZ)** — institui a NF-e e vincula o leiaute e as regras de validação ao Manual de Orientação do Contribuinte (MOC) e às Notas Técnicas publicadas no Portal Nacional: https://www.confaz.fazenda.gov.br/legislacao/ajustes/2005/aj_007_05
- **Lei Complementar nº 214/2025 (Planalto)** — institui o IBS, a CBS e o Imposto Seletivo (IS): https://www.planalto.gov.br/ccivil_03/leis/lcp/lcp214.htm
- **Decreto nº 12.955/2026 (alterado até o Decreto nº 13.194/2026, de 02/12/2026 — Planalto)** e **Resolução CGIBS nº 6/2026 (alterada pela Resolução CGIBS nº 23/2026)** — regulamentam a CBS e o IBS, definindo a transição tributária e obrigações acessórias: https://www.planalto.gov.br/ccivil_03/_ato2023-2026/2026/decreto/d12955.htm
- **Ato Conjunto RFB/CGIBS nº 1/2025 (DOU)** — obrigações acessórias do IBS/CBS em 2026: https://www.in.gov.br/web/dou/-/ato-conjunto-rfb/cgibs-n-1-de-22-de-dezembro-de-2025-677624586
- **Ato Técnico Conjunto SUFIS/CGIBS nº 13/2026 (DOU 02/12/2026)** — aprova a vigência em produção para 14/12/2026 da **NT 2026.008 v1.02** (campos de valor líquido e manutenção de IBS/CBS/IS fora de `vProd`, e fora de `vItem`/`vNF` em 2025–2026).
- **Portal Nacional da NF-e — Notas Técnicas vigentes** (**NT 2023.004 v1.20** / Regra `W16-10`, **NT 2025.002-RTC v1.53** / `<det><vItem>` e Regras `VB01-10` e `VB01-20`, **NT 2026.006 v1.02**, **NT 2026.008 v1.02**): https://www.nfe.fazenda.gov.br/portal/listaConteudo.aspx?tipoConteudo=04BIflQt1aY=
- **Portal Nacional da NF-e — Manuais (MOC 7.0)**: https://www.nfe.fazenda.gov.br/portal/listaConteudo.aspx?tipoConteudo=ndIjl+iEFdE=
- **Portal do CT-e — Notas Técnicas**: https://www.cte.fazenda.gov.br/portal/listaConteudo.aspx?tipoConteudo=Y0nErnoZpsg=

### Fórmula Didática do `Valor da Nota Proporcional : NF Item (Todos) SOMA`

O valor exibido na coluna **`Valor da Nota Proporcional : NF Item (Todos) SOMA`** representa a participação efetiva de cada item (ou prestação) no **Valor Total do Documento Fiscal (`vNF` / `vTPrest`)**, e **não** o valor bruto isolado do produto (`vProd`).

#### 1. Regra por Tipo de Documento e Quantidade de Itens

- **CT-e / GTV-e / CT-e Simplificado / CT-e OS (Item único `1`)**: igual ao valor total da prestação (`<vPrest><vTPrest>`, `<total><vTPrest>` ou soma de `<detGTV><infEspecie><vEspecie>`).
- **NF-e / NFC-e com 1 único item (`det.len() == 1`)**: igual ao valor total da nota (`<ICMSTot><vNF>` ou `<total><vNFTot>`), preservando exatamente o valor fiscal do documento.
- **NF-e / NFC-e com múltiplos itens (`det.len() > 1`)**:
  - **Linha sintética `Item 0` (totalizador)**: `Valor Total : NF (Todos) SOMA = vNF` e `Valor da Nota Proporcional : NF Item (Todos) SOMA = 0.00`.
  - **Linhas dos itens `1..N`**: `Valor Total : NF (Todos) SOMA = 0.00` (para não duplicar o total da nota em somatórios por coluna) e `Valor da Nota Proporcional : NF Item (Todos) SOMA` calculado na ordem de prioridade abaixo.

#### 2. Prioridade de Cálculo por Item (`Valor Total do Item (VB01-10)` e `Valor da Nota Proporcional`)

1. **Prioridade 1 — Tag explícita `<det><vItem>` (`NT 2025.002-RTC v1.53` / `NT 2026.008 v1.02`)**: quando informada no XML do item, é utilizada diretamente.
2. **Prioridade 2 — Fórmula oficial `VB01-10` / `W16-10` (`MOC 7.0` / `NT 2023.004 v1.20` / `NT 2025.002-RTC v1.53`)**:

> `vItem = vProd (se indTot != 0) - vDesc - vICMSDeson (se indDeduzDeson = 1) + vICMSST + vICMSMonoReten + vFCPST [omitidos se veicProd/tpOp = 2] + vFrete + vSeg + vOutro + vII + vIPI + vIPIDevol + PISST/vPIS (se indSomaPISST = 1) + COFINSST/vCOFINS (se indSomaCOFINSST = 1)`

3. **Prioridade 3 — Rateio proporcional a `vNF` (último recurso)**:
   - Se `|Soma(vItem) - vNF| <= R$ 0,02`, adota-se o próprio `vItem` exato de cada item (sem distorção por arredondamento).
   - Se houver diferença global superior a `R$ 0,02` (por exemplo, acréscimo ou desconto global em `<ICMSTot>` não rateado nos itens), calcula-se `vItem * (vNF / Soma(vItem))` (ou `vProd * (vNF / Soma(vProd))` caso `Soma(vItem) == 0`).

#### 3. Composição Detalhada — Campos que Entram e Campos que Não Entram no Cálculo

| Sinal / Regra | Campo / Tag XML no Item | Significado Fiscal | Fundamento Legal / NT |
| :--- | :--- | :--- | :--- |
| **`+`** (se `indTot != 0`) | `<det><prod><vProd>` e `<indTot>` | Valor bruto do produto/serviço; zerado se `indTot = 0` (brinde/remessa simbólica) | Ajuste SINIEF 07/2005; MOC 7.0 (Regra I17b / W07-10) |
| **`-`** | `<det><prod><vDesc>` | Desconto incondicional concedido no item | Lei nº 10.833/2003, art. 1º, § 3º, V, "a"; W16-10 |
| **`-`** (se `indDeduzDeson = 1`) | `<ICMS*><vICMSDeson>` e `<indDeduzDeson>` | ICMS desonerado somente quando dedutível do total da nota | NT 2023.004 v1.20 (W16-10 / VB01-10) |
| **`+`** (se `tpOp != 2`) | `<ICMS*><vICMSST>` e `<veicProd><tpOp>` | ICMS-ST cobrado do destinatário (omitido em faturamento direto de veículos, `tpOp = 2`) | LC 87/1996; MOC 7.0 (W16-10 / VB01-20) |
| **`+`** (se `tpOp != 2`) | `<ICMS15><vICMSMonoReten>` | ICMS monofásico próprio sujeito à retenção (combustíveis CST 15) | NT 2023.001 / NT 2025.002-RTC (VB01-10) |
| **`+`** (se `tpOp != 2`) | `<ICMS*><vFCPST>` | Fundo de Combate à Pobreza retido por ST | NT 2016.002; MOC 7.0 (W16-10) |
| **`+`** | `<det><prod><vFrete>` | Frete cobrado do destinatário e rateado no item | LC 87/1996, art. 13, § 1º; RIPI art. 190, § 1º |
| **`+`** | `<det><prod><vSeg>` | Seguro cobrado do destinatário e rateado no item | LC 87/1996, art. 13, § 1º; RIPI art. 190, § 1º |
| **`+`** | `<det><prod><vOutro>` | Outras despesas acessórias debitadas ao comprador | LC 87/1996, art. 13, § 1º; RIPI art. 190, § 1º |
| **`+`** | `<imposto><II><vII>` | Imposto de Importação incidente no item | MOC 7.0 (W16-10 / VB01-10) |
| **`+`** | `<imposto><IPI><IPITrib><vIPI>` | IPI destacado na nota (integra o valor total cobrado na operação) | Decreto nº 7.212/2010 (RIPI), art. 190, § 1º; W16-10 |
| **`+`** | `<impostoDevol><IPI><vIPIDevol>` | IPI devolvido em notas de devolução | NT 2013.005; MOC 7.0 (W16-10) |
| **`+`** (se `indSomaPISST = 1`) | `<PISST><vPIS>` e `<indSomaPISST>` | PIS-ST somente quando marcado para compor o total | NT 2020.005; W16-10 / VB01-10 |
| **`+`** (se `indSomaCOFINSST = 1`) | `<COFINSST><vCOFINS>` e `<indSomaCOFINSST>` | COFINS-ST somente quando marcado para compor o total | NT 2020.005; W16-10 / VB01-10 |
| **Não soma** | `<ICMS*><vICMS>`, `<vFCP>`, `<vFCPSTRet>`, `<ICMS61><vICMSMonoRet>` | Tributos já embutidos em `vProd` ou retidos em etapa anterior | Rejeição 610 / MOC 7.0 (W16-10) |
| **Não soma (2025–2026)** | `<IBSCBS>` (`vIBS`, `vCBS`) e `<IS>` (`vIS`) | Exceção 1 de `VB01-10`: em 2025 e 2026 não integram `vProd`, `vItem` nem `vNF` | LC 214/2025; NT 2025.002-RTC v1.53; NT 2026.008 v1.02 |

#### 4. Exemplo Numérico Didático (NF-e com IPI, Frete e Desconto)

Considere uma NF-e fictícia com 2 itens e `vNF = R$ 1.240,00` no `<ICMSTot>`:

- **Item 1**: `vProd = 1.000,00`, `vDesc = 50,00`, `vFrete = 30,00`, `vIPI = 100,00` -> `vItem = 1.000,00 - 50,00 + 30,00 + 100,00 = R$ 1.080,00`.
- **Item 2**: `vProd = 160,00`, sem IPI/despesas -> `vItem = R$ 160,00`.
- **Conferência**: `Soma(vItem) = 1.080,00 + 160,00 = R$ 1.240,00` (diferença para `vNF` = `R$ 0,00 <= R$ 0,02`).
- **Resultado no CSV/XLSX (`-r`)**:
  - `Item 0`: `Valor Total = 1240.00` | `Valor da Nota Proporcional = 0.00`
  - `Item 1`: `Valor Total = 0.00` | `Valor da Nota Proporcional = 1080.00`
  - `Item 2`: `Valor Total = 0.00` | `Valor da Nota Proporcional = 160.00`
---

## Principais Recursos

- **Leitura direta de `.zip` e `.xml` soltos (sem extração em disco)**: processa 1 `.zip` por vez com paralelismo intra-ZIP via `pread` + `rayon`, mantendo o consumo de RAM reduzido mesmo em lotes com dezenas de milhões de XMLs.
- **Dois modos de execução**:
  - **Em memória (padrão)**: máxima velocidade em RAM.
  - **Out-of-core (`-b` / `--buffer`)**: particionamento em disco com *hash sharding* (`postcard` + `zstd`), grafo compacto `CteComponents` $O(V)$ e *K-Way External Merge Sort* com ordenação idêntica ao modo em memória (`<N/D>` primeiro).
- **Amostragem estratificada em streaming (`--amostragem`)**:
  - Memória $O(n)$ por tipo de documento fiscal (CT-e, NF-e completa com todos os seus itens e e-Financeira).
  - Combina **maiores valores** (`--maiores x`) e **amostragem aleatória uniforme disjunta** (`--random y`), com `--seed` determinística (FNV-1a 64-bit) para reprodutibilidade entre execuções e versões do compilador.
- **Compatibilidade com leiautes oficiais vigentes (dezembro de 2026)**:
  - **NF-e / NFC-e**: v4.00, NT 2023.004 (`W16-10`, `indDeduzDeson`), NT 2024.003 (`agropecuario`), NT 2025.002 (`IBSCBS`, `IS`, `det/vItem`, `VB01-10`, monofásico Ad Rem / Ad Valorem, `gALCZFMCBS`, `cIndOp`, `DFeReferenciado`), NT 2026.006 v1.02 (`gPgtoVinc`) e NT 2026.008 v1.02 (`vUnComLiq`, `vProdLiq`, `vProdLiqTot`, `ICMSPrevistoPagtoAntecip`).
  - **CT-e**: v3.00 / v4.00 (`cteProc`, `CTe`), GTV-e mod. 64 (`GTVeProc`/`GTVe`), CT-e Simplificado (`cteSimpProc`/`CTeSimp`), CT-e OS mod. 67 (`cteOSProc`/`CTeOS`), NT 2026.001 (`pgtoVinc`), NT 2026.002 (`pagAnt`, `tpPagAnt`, `ISUFemit`), NT 2026.004 (`gMultaJuros/chCTeRef`, CNPJ alfanumérico) e `<dest><locEnt>` / `<rem><locColeta>`.
  - **Eventos e Cancelamentos**: `procEventoCTe`, `eventoCTe`, `procEventoNFe`, `evento`, `procCancCTe`, `procCancNFe`, incluindo homologação por `cStat` `101`, `135`, `136`, `151` e `155`, registro de passagem (`modalOutro`, `ctg`), comprovante de entrega (`evCECTe`) e pedidos de prorrogação sem falsos positivos.
  - **e-Financeira (SPED)**: `evtMovOpFin`, `evtMovOpFinAnual`, `loteEventos`, `loteEventosAssincrono` (v1.2.1 a v1.6.0 / ADE Cofis nº 17/2026).
- **Tratamento robusto de encodings e caracteres**:
  - Detecção automática de BOM (`UTF-8`, `UTF-16LE`, `UTF-16BE`) e declaração XML (`UTF-8`, `ISO-8859-1`, `Windows-1252`), com *fallback* automático para `Windows-1252`.
  - Sanitização de `\r\n`, `\r`, `\n`, `\t`, caracteres de controle e sequências literais (`\n`, `\r`, `\t`) **ativa por padrão** (desativável para escapes literais via `--keep-escapes`), além de `--collapse-spaces` para colapsar espaços múltiplos.
  - Normalização canônica em **caixa alta (`A-Z0-9`)** para chaves de acesso de 44 caracteres e suporte completo a **CNPJ alfanumérico** (`format_cnpj_alnum`).
- **Correlação bidirecional completa via Grafo `DSU` (`CteComponents` $O(V)$)**:
  - Calcula componentes conexas de CT-es e propaga correlações bidirecionais idênticas nos modos em memória e *out-of-core* (`CT-e <-> NF-e`, `CT-e <-> CT-e`, `NF-e <-> CT-e`, `NF-e <-> NF-e`), incluindo `NFref` (`refNFe`, `refNFeSig`, `refCTe`), `DFeReferenciado`, `gCompraGov/refDFeAnt`, `gPagAntecipado`/`pagAnt`, `gPgtoVinc`/`pgtoVinc` (`gMultaJuros/chCTeRef`) e `ferrov/trafMut/chCTeFerrOrigem`.
- **Layout de 56 colunas (`-r` / `--receita`)**:
  - Por padrão, exibe **todas** as chaves correlacionadas (CT-es e NF-es) na coluna `Inf. NFe - Chave de acesso da NF-e : ConhecimentoInformacaoNFe`, tanto em linhas de CT-e quanto de NF-e.
  - Use `--diversos` para reproduzir estritamente os extratos do ContÁgil/Receita Federal (`*DIVERSOS*` em CT-es com múltiplas NF-es e `<N/D>` em NF-es).

**Tipagem nativa das colunas** (`-r`): inteiros (`CRT`, Nº da Nota, Nº do Item, CFOP, Nº da DI),
ponto flutuante (bases, alíquotas e valores) e datas (`DD/MM/YYYY` no CSV, data real no XLSX).
`Código NCM` permanece textual para preservar zeros à esquerda. `<N/D>` e `*DIVERSOS*` são
preservados como texto. Não há flag de formatação: o CSV emite literais numéricos nativos
(`1234.56`) e o XLSX aplica máscara de exibição (`#,##0.00`, `#,##0.0000`, `dd/mm/yyyy`).

- **Filtro por chaves de acesso (`-f` / `--filtro <ARQUIVO>`)**:
  - Retém em streaming apenas documentos cujas chaves de 44 caracteres constam no arquivo texto (incluindo `<rem><infNFe>` nos CT-es); com `-e`, lista as chaves ausentes em `stdout` (uma por linha, sem cabeçalho) e o balanço em `stderr`.
- **Auditoria de consistência (`-C` / `--check`)**:
  - Varredura SAX concorrente em streaming ($O(1)$ por XML validado) diretamente nos `.zip`s e `.xml`s soltos para identificar tags não mapeadas (1,3M+ XMLs validados em ~10s com ~16 MiB de RAM).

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

## Uso e Opções de Linha de Comando

```text
read-xml [OPTIONS]
```

| Opção | Descrição |
| --- | --- |
| `--amostragem <AMOSTRAGEM>` | Retém no máximo N documentos fiscais por tipo durante a extração XML (amostragem em streaming) |
| `--maiores <AMOSTRA_MAIORES>` | Com `--amostragem`: retém X documentos fiscais com os maiores valores |
| `--random <AMOSTRA_ALEATORIA>` | Com `--amostragem`: retém Y documentos fiscais aleatórios uniformemente |
| `--seed <SAMPLE_SEED>` | Com `--amostragem`: semente determinística opcional para reprodutibilidade |
| `-p, --path <PATH>` | Caminho de arquivo `.zip`/`.xml` ou diretório (padrão: busca recursiva no diretório atual) |
| `-m, --max_depth <MAX_DEPTH>` | Profundidade máxima na busca recursiva de arquivos |
| `-c, --csv` | Gera arquivos CSV (`;` por padrão) |
| `-d, --delimiter <DELIMITER>` | Define o delimitador CSV (ou via `DELIMITER_CSV`; padrão: `;`) |
| `-a, --avoid` | Evita gerar planilhas `.xlsx` |
| `--memory-mode <MODE>` | Modo de memória do Excel: `constant`, `low` (padrão) ou `memory` |
| `-b, --buffer` | Execução *out-of-core* em disco (limita pico de RAM e força Excel `constant`) |
| `-r, --receita` | Converte saída de CT-e e NF-e para o layout de 56 colunas |
| `-f, --filtro <ARQUIVO>` | Filtra documentos fiscais pelas chaves de 44 caracteres listadas em arquivo texto (alias: `--chaves`) |
| `--diversos` | Com `-r`: usa `*DIVERSOS*` em CT-es e `<N/D>` em NF-es (compatível com extratos da Receita/ContÁgil) |
| `--collapse-spaces` | Colapsa dois ou mais espaços consecutivos em um único espaço |
| `-k, --keep-escapes` | Mantém sequências literais (`\n`, `\r`, `\t`) intactas sem convertê-las em espaço (a limpeza é ativa por padrão) |
| `-i, --itens <ITENS>` | Quantidade máxima de itens NCM/Tomador consolidados (padrão: `100`) |
| `-l, --linhas <LINHAS>` | Gera arquivos `.txt` particionados (`nfes-00001.txt`, `ctes-00001.txt`) com até N chaves (`>= 900`) |
| `-e, --exibir-chaves-nao-encontradas` | Exibe chaves referenciadas não encontradas; com `--filtro`, lista chaves ausentes do filtro em `stdout` |
| `--exibir-correlacoes` | Exibe o mapa detalhado de correlações CT-e ↔ NF-e |
| `-C, --check` | Verifica tags XML não mapeadas nos `.zip`s e `.xml`s soltos (sem gerar planilhas) |
| `-s, --structure <XML>` | Infere e imprime struct Rust compatível com `serde` a partir de um XML |
| `-n, --nodes <XML>` | Lista todos os caminhos e nós de um arquivo XML |
| `-g, --generate <SHELL>` | Gera autocompletar para shell (`bash`, `elvish`, `fish`, `powershell`, `zsh`) |
| `-t, --time` | Exibe o tempo total de execução |
| `-w, --wipe_terminal` | Limpa a tela do terminal antes da execução |
| `-v, --verbose` | Exibe mensagens detalhadas durante o processamento |

### Exemplos Práticos

```bash
# Processar todos os .zip e .xml em modo out-of-core gerando CSVs e XLSXs no layout de 56 colunas
# exibindo todas as chaves correlacionadas (CT-es e NF-es)
read-xml -ctrb --collapse-spaces

# Reproduzir o padrão estrito da Receita/ContÁgil (*DIVERSOS* / <N/D>) apenas em CSV
read-xml -catrb --diversos --collapse-spaces

# Filtrar documentos pelas chaves de 44 caracteres e salvar chaves ausentes em arquivo
read-xml -catrb -f chaves_extraidas.txt -e > chaves_nao_encontradas.txt

# Amostra de 1.000 documentos por tipo (800 maiores valores + 200 aleatórios com seed fixa)
read-xml -catrb --amostragem 1000 --maiores 800 --random 200 --seed 1973

# Auditar tags XML não mapeadas diretamente nos arquivos .zip (1,3M+ XMLs com ~16 MiB de RAM)
read-xml -C

# Gerar struct Rust a partir de um XML de exemplo
read-xml -s documento.xml > struct_gerada.rs
```

---

## Arquitetura do Projeto

```text
read_xml/
├── scripts/
│   ├── atualizar_cfop.py             # Atualiza src/export/cfop.rs via Portal NF-e (IT 2023.002)
│   ├── atualizar_ncm.py              # Atualiza src/export/ncm.rs via API Siscomex/RFB
│   ├── auditar-tabelas-oficiais.py   # Audita fontes oficiais (Siscomex, CONFAZ, EFD)
│   ├── auditar-valor-proporcional.py # Audita XML original vs ContÁgil vs read-xml
│   ├── comparar-receita.py           # Compara CSVs gerados contra extratos da Receita Federal
│   ├── verificar-chave.py            # Auditoria tripla estratificada XML vs ContÁgil vs read-xml
│   └── gerar_validacao.py            # Sincroniza src/xml_validation.rs e audita ZIPs reais
├── tests/
│   ├── cli_elapsed_time_stderr.rs    # Garante saída de tempo/diagnóstico no stderr
│   └── legislacao_nov_2026.rs        # Regressão de conformidade tributária (novembro/2026)
└── src/
    ├── main.rs                       # Ponto de entrada e seleção do pipeline
    ├── lib.rs                        # Fachada pública da biblioteca
    ├── error.rs                      # Definição tipada de erros (XmlParserError)
    ├── xml_validation.rs             # Varredura SAX e validação de tags via serde_introspect
    ├── cli/                          # Argumentos (clap), barras de progresso e inspeção de nós
    ├── core/                         # Domínio fiscal, agregações, eventos, grafo DSU e amostragem
    ├── pipeline/                     # Motores in-memory e out-of-core (zstd + postcard + k-way merge)
    ├── export/                       # Exportadores CSV/XLSX, layout 56 colunas e tabelas oficiais
    ├── utils/                        # Encodings, sanitização de texto, normalização e regex
    └── xml_structs/                  # Schemas Serde (NF-e, CT-e, GTV-e, CTeSimp, CTeOS, Eventos, e-Financeira)
```

---

## Auditoria, Tabelas Oficiais e Testes

```bash
# Auditoria tripla estratificada de NF-e (20% no topo em nº de itens + 80% aleatórias) e CT-e
./scripts/verificar-chave.py -r DadosAdicionais-NFe.csv -g documentos_fiscais-nfes.csv -n 30 -p 20 -d
./scripts/verificar-chave.py -r DadosAdicionais-CTe.csv -g documentos_fiscais-ctes.csv -n 30 -s 1973 -d

# Comparação global em todas as 56 colunas (tolerância numérica nativo vs BR)
./scripts/comparar-receita.py DadosAdicionais-NFe.csv documentos_fiscais-nfes.csv --all
./scripts/comparar-receita.py DadosAdicionais-CTe.csv documentos_fiscais-ctes.csv --all

# Atualizar tabelas oficiais (opcional)
./scripts/atualizar_cfop.py
./scripts/atualizar_ncm.py

# Verificar sincronismo entre structs XML e validador (-C)
./scripts/gerar_validacao.py --check

# Formatação, lint, testes e benchmarks
cargo fmt --check
cargo clippy --all-targets
cargo test
cargo bench
```

---

## Licença

Distribuído sob a licença **BSD-3-Clause**. Consulte os arquivos de licença no repositório para mais detalhes.
