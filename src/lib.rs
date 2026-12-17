//! # Motor de Processamento e Análise de Documentos Fiscais Eletrônicos (DF-e)
//!
//! O `read_xml` realiza a varredura concorrente, correlação transitiva,
//! validação estrutural, amostragem estratificada e exportação de documentos fiscais
//! brasileiros (NF-e, NFC-e, CT-e, GTV-e, CT-e Simplificado, CT-e OS, Eventos e e-Financeira).

/*
src/
├── main.rs                    # Ponto de entrada (CLI Runner / ExitCode)
├── lib.rs                     # Fachada publica e orquestracao dos submodulos
├── error.rs                   # Definicao tipada de erros (XmlParserError / XmlParserResult)
├── xml_validation.rs          # Varredura SAX streaming para auditoria de tags (-C)
├── example_iso_8859_1.rs      # Testes de leitura e fallback ISO-8859-1
├── example_utf8.rs            # Testes de desserializacao UTF-8
├── example_windows_1252.rs    # Testes de leitura e fallback Windows-1252
│
├── audit/                     # MOTOR NATIVO DE AUDITORIA (`read-xml audit`)
│   ├── mod.rs                 # Subcomandos, amostragem estratificada e execucao Rayon
│   ├── index.rs               # Indexacao pelo Central Directory dos .zip e .xml soltos
│   ├── dsu.rs                 # Grafo DSU independente por modelo (for_each_xml_input + Mutex)
│   └── compare.rs             # Comparacao estrita (Mandamento 02), CSTs e dump XML indentado
│
├── cli/                       # INTERFACE DE LINHA DE COMANDO E TERMINAL
│   ├── mod.rs
│   ├── args.rs                # Definicao dos argumentos e subcomandos (Clap)
│   ├── nodes.rs               # Inspecao de nos XML de baixo nivel (-n)
│   └── progress.rs            # Gerenciamento de barras de progresso (Indicatif)
│
├── core/                      # MOTOR DE REGRAS DE NEGOCIO E DOMINIO FISCAL
│   ├── mod.rs
│   ├── aggregations.rs        # Agrupamentos analiticos por NCM e Tomador
│   ├── chave.rs               # Struct Chave em pilha (44 bytes, DV Mod 11, alfanumerica)
│   ├── cnpj.rs                # Tipo Cnpj em pilha (alfanumerico, IN RFB 2.229/2024)
│   ├── colecao_fiscal.rs      # Repositorio consolidado (ColecaoFiscal) e ordenacao
│   ├── cpf.rs                 # Tipo Cpf em pilha (validacao DV e formatacao)
│   ├── dv_check.rs            # Verificacao nao destrutiva de DV (Chave, CNPJ, CPF)
│   ├── event.rs               # Vinculacao de eventos e cancelamentos
│   ├── graph.rs               # Algoritmo DSU compacto estratificado por modelo
│   ├── information.rs         # Despachante de parsers (Information / StructExtension)
│   ├── key_filter.rs          # Filtro por chaves de acesso de 44 caracteres (-f)
│   ├── modelo.rs              # Catalogo oficial Tabela 4.1.1 SPED/DF-e (ModeloDoc)
│   └── sampling.rs            # Amostragem estratificada em streaming O(n)
│
├── export/                    # GERADORES DE SAIDA TABULAR E TABELAS FISCAIS
│   ├── mod.rs
│   ├── cfop.rs                # Tabela oficial CONFAZ / IT 2023.002 de CFOP
│   ├── cst.rs                 # Tabela oficial 4.3.3/4.3.4 de CST PIS/COFINS
│   ├── csv.rs                 # Gravador otimizado de CSV (lote e streaming)
│   ├── natureza.rs            # Tabela 4.3.7 e CFOPs geradores de credito
│   ├── ncm.rs                 # Tabela oficial Siscomex/RFB de NCM
│   ├── receita.rs             # Layout padrao Receita Federal (56 colunas, DocsFiscais)
│   └── excel/                 # Submodulo dedicado a geracao de planilhas XLSX
│       ├── mod.rs             # Re-exportacao dos componentes Excel
│       ├── writer.rs          # Gravacao de planilhas, tabelas e chunks (rust_xlsxwriter)
│       ├── format.rs          # Estilos, fontes e regras visuais de celulas
│       ├── memory_mode.rs     # Perfis de consumo de RAM (Constant, Low, Memory)
│       ├── auto_fit.rs        # Ajuste paralelo de largura das colunas (Calibri/Rayon)
│       └── overflow_guard.rs  # Bloqueio de transbordamento em passagem unica (zero-alloc)
│
├── pipeline/                  # MOTORES DE EXECUCAO SOBRE FONTES XML (.zip E .xml)
│   ├── mod.rs                 # Fachada do pipeline, contadores e resumo de execucao
│   ├── memory.rs              # Pipeline integral em memoria (maxima velocidade)
│   ├── out_of_core.rs         # Pipeline em disco (-b) com sharding + K-way merge sort
│   ├── spill_codec.rs         # Codec postcard + zstd e iterador de merge sort
│   └── zip_source.rs          # Leitura paralela intra-ZIP e inter-ZIP via pread + spill >64MiB
│
├── utils/                     # UTILITARIOS, TRAITS AUXILIARES E REGEX
│   ├── mod.rs
│   ├── common.rs              # Caminhos, datas NaiveDate, tolerancia float e inferencia -s
│   ├── group_by_hashmap.rs    # Extensao para agrupamento concorrente via Rayon
│   ├── regex.rs               # Regex/RegexSet estaticos e chave de formato de coluna
│   ├── traits.rs              # Encodings XML, sanitizacao de texto, Option/Slice exts
│   └── unique_with_cows.rs    # Deduplicacao deterministica e comparativo com Cow
│
└── xml_structs/               # SCHEMAS XML (SERDE DTOs)
    ├── mod.rs
    ├── agente.rs              # Participantes (emit, dest, rem, exped, receb, toma)
    ├── assinaturas.rs         # Assinaturas digitais XMLDSig
    ├── aut_xml.rs             # Autorizacoes de download, protocolos e resp. tecnico
    ├── cancelamento.rs        # Estruturas base de cancelamento homologado
    ├── cancelamento_cte.rs    # Cancelamento de CT-e (procCancCTe)
    ├── cancelamento_nfe.rs    # Cancelamento de NF-e (procCancNFe)
    ├── cobranca.rs            # Grupo de cobranca (fatura e duplicatas)
    ├── cte.rs                 # CT-e 3.00/4.00, GTV-e (64), CTeSimp (57) e CTeOS (67)
    ├── cte_detalhamento.rs    # Modais (rodo, aereo, aquav, ferrov, multi) e infDoc
    ├── cte_evento.rs          # Eventos de CT-e (CC-e, cancelamento, redespacho, CE, etc.)
    ├── efinanceira.rs         # SPED e-Financeira (evtMovOpFin, anual e lotes)
    ├── endereco.rs            # Enderecos fiscais normalizados
    ├── entrega.rs             # Locais de entrega/coleta e agendamentos
    ├── impostos.rs            # ICMS (incl. mono/61), IPI, ISS, PIS, COFINS, II e IBS/CBS/IS
    ├── integrated_dev_env.rs  # Bloco <ide> (identificacao, NFref, tomador, pagAnt)
    ├── nfe.rs                 # NF-e/NFC-e (nfeProc/NFe), calculo VB01-10 e det/vItem
    ├── nfe_detalhamento.rs    # Itens, produtos, DI, exportacao, combustiveis e transp
    ├── nfe_evento.rs          # Eventos de NF-e (cancelamento, CC-e, prorrogacao, passagem)
    ├── pagamento.rs           # Formas de pagamento (<pag>, <detPag>, <card>)
    ├── ret_evento.rs          # Protocolos de retorno de evento (<retEvento>)
    └── tomador.rs             # CodigoTomador tipado e resolucao estrita (art. 340 ANTT)
*/

pub mod audit;
mod cli;
mod core;
mod error;
#[cfg(test)]
mod example_iso_8859_1;
#[cfg(test)]
mod example_utf8;
#[cfg(test)]
mod example_windows_1252;
mod export;
mod pipeline;
mod utils;
mod xml_structs;
mod xml_validation;

pub use self::{
    audit::*,
    cli::*,
    core::*,
    error::{XmlParserError, XmlParserResult},
    export::*,
    pipeline::*,
    utils::*,
    xml_structs::*,
    xml_validation::*,
};
