//! # Transformação para o Layout Padrão da Receita Federal (56 Colunas)
//!
//! Converte documentos [`InfoCte`] e [`InfoNfe`] para o esquema tabular unificado
//! utilizado nos extratos da Receita Federal (`2026-CTe-*.csv`, `2026-NFe-*.csv`),
//! com acesso direto tipado aos campos (sem reflexão Serde), formatação numérica
//! brasileira, normalização de chaves/NCM, geração da linha sintética `Item 0` para
//! NF-es multi-item, cálculo de valor proporcional e tabelas fiscais completas
//! (CONFAZ CFOP, CST PIS/COFINS e Natureza da Base de Cálculo).

use chrono::NaiveDate;
use claudiofsr_lib::StrExtension;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fmt,
};
use struct_iterable::Iterable;

use crate::{
    InfoExtension, SanitizeText, lookup_cfop_desc, lookup_cst_pis_cofins_desc,
    lookup_natureza_bc_desc, lookup_ncm_desc,
    xml_structs::{cte::InfoCte, nfe::InfoNfe, tomador::CodigoTomador},
};

pub const INDEFINIDO: &str = ""; // <N/D>
const DIVERSOS: &str = "*DIVERSOS*";

/// Opções de geração do layout padrão da Receita Federal.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReceitaOptions {
    /// `--diversos`: `*DIVERSOS*` em CT-es com múltiplas NF-es e `<N/D>` em NF-es.
    pub diversos: bool,
}

impl ReceitaOptions {
    #[inline]
    pub const fn new(diversos: bool) -> Self {
        Self { diversos }
    }
}

impl From<bool> for ReceitaOptions {
    #[inline]
    fn from(diversos: bool) -> Self {
        Self { diversos }
    }
}

// =============================================================================
// TIPOS DE COLUNA: inteiros, floats e datas nativos em CSV e XLSX
// =============================================================================
use serde::Serializer;

/// Inteiro nativo (`CRT`, Nº da Nota, Nº do Item, CFOP, Nº da DI).
/// `Text` preserva `<N/D>` e `*DIVERSOS*` sem perder informacao.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ReceitaInt {
    Num(u64),
    Text(String),
}

/// Ponto flutuante nativo (valores monetarios e aliquotas).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ReceitaFloat {
    Num(f64),
    Text(String),
}

/// Data nativa (`Dia da Emissao`); `Text` preserva `<N/D>`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum ReceitaDate {
    Date(NaiveDate),
    Text(String),
}

/// Partes comuns aos três tipos de coluna: Default, `<N/D>`, texto e colapso.
macro_rules! impl_receita_common {
    ($ty:ident) => {
        impl Default for $ty {
            fn default() -> Self {
                Self::Text(INDEFINIDO.to_string())
            }
        }
        impl $ty {
            /// Valor ausente (`<N/D>`).
            pub fn nd() -> Self {
                Self::Text(INDEFINIDO.to_string())
            }
            /// Referência textual (vazia quando o valor é nativo).
            pub fn text(&self) -> &str {
                match self {
                    Self::Text(t) => t,
                    _ => "",
                }
            }
            /// Colapsa valores idênticos; divergentes viram `*DIVERSOS*`.
            pub fn collapse<'a, I: Iterator<Item = &'a Self>>(mut it: I) -> Self {
                let Some(first) = it.next() else {
                    return Self::nd();
                };
                if it.all(|v| v == first) {
                    first.clone()
                } else {
                    Self::Text(DIVERSOS.to_string())
                }
            }
        }
    };
}
impl_receita_common!(ReceitaInt);
impl_receita_common!(ReceitaFloat);
impl_receita_common!(ReceitaDate);

impl Serialize for ReceitaInt {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Num(v) => s.serialize_u64(*v),
            Self::Text(t) => s.serialize_str(t),
        }
    }
}
impl fmt::Display for ReceitaInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Num(v) => write!(f, "{v}"),
            Self::Text(t) => write!(f, "{t}"),
        }
    }
}
impl Serialize for ReceitaFloat {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Num(v) => s.serialize_f64(*v),
            Self::Text(t) => s.serialize_str(t),
        }
    }
}
impl fmt::Display for ReceitaFloat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Num(v) => write!(f, "{v}"),
            Self::Text(t) => write!(f, "{t}"),
        }
    }
}
impl Serialize for ReceitaDate {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Date(d) => s.serialize_str(&d.format("%d/%m/%Y").to_string()),
            Self::Text(t) => s.serialize_str(t),
        }
    }
}
impl fmt::Display for ReceitaDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Date(d) => write!(f, "{}", d.format("%d/%m/%Y")),
            Self::Text(t) => write!(f, "{t}"),
        }
    }
}
impl ReceitaDate {
    /// Data nativa para a projeção XLSX (`None` quando ausente ou textual).
    pub fn as_naive_date(&self) -> Option<NaiveDate> {
        match self {
            Self::Date(d) => Some(*d),
            _ => None,
        }
    }
}

/// Data nativa do Excel: serializa via `rust_xlsxwriter` (serial + máscara `dd/mm/yyyy`).
///
/// Usada apenas na projeção `ReceitaXlsx`; o CSV mantém `DD/MM/YYYY` textual.
#[derive(Debug, Default, Clone, PartialEq, Deserialize)]
pub struct ReceitaExcelDate(pub Option<NaiveDate>);

impl Serialize for ReceitaExcelDate {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        rust_xlsxwriter::serialize_option_datetime_to_excel(&self.0, s)
    }
}

/// Tipos da projeção XLSX por classe de coluna.
#[macro_export]
macro_rules! receita_xlsx_ty {
    (text) => {
        String
    };
    (int) => {
        $crate::ReceitaInt
    };
    (float) => {
        $crate::ReceitaFloat
    };
    (date) => {
        $crate::ReceitaExcelDate
    };
}
/// Conversão `InfoReceita` -> `ReceitaXlsx` por classe de coluna.
#[macro_export]
macro_rules! receita_to_xlsx {
    ($v:expr, date) => {
        $crate::ReceitaExcelDate($v.as_naive_date())
    };
    ($v:expr, $k:ident) => {
        $v.clone()
    };
}

impl ReceitaInt {
    /// Converte `Option<T>` inteiro preservando ausencia como `<N/D>`.
    pub fn from_opt<T: Into<u64>>(opt: Option<T>) -> Self {
        opt.map_or_else(Self::nd, |v| Self::Num(v.into()))
    }
    /// Interpreta texto numerico; mantem o texto original quando nao numerico.
    pub fn parse(s: &str) -> Self {
        s.trim()
            .parse::<u64>()
            .map_or_else(|_| Self::Text(s.to_string()), Self::Num)
    }
    pub fn num(&self) -> Option<u64> {
        match self {
            Self::Num(v) => Some(*v),
            _ => None,
        }
    }
    pub fn to_spill(&self) -> Result<u64, String> {
        match self {
            Self::Num(v) => Ok(*v),
            Self::Text(t) => Err(t.clone()),
        }
    }
    pub fn from_spill(v: Result<u64, String>) -> Self {
        match v {
            Ok(n) => Self::Num(n),
            Err(t) => Self::Text(t),
        }
    }
    /// Ordenacao: `<N/D>` primeiro, depois numericos, depois textos.
    pub fn cmp_key(&self) -> (u8, u64, &str) {
        match self {
            Self::Text(t) if t == INDEFINIDO => (0, 0, ""),
            Self::Num(v) => (1, *v, ""),
            Self::Text(t) => (2, 0, t.as_str()),
        }
    }
}

impl ReceitaFloat {
    /// Valor monetario com 2 casas (arredondamento_half_up sobre f64).
    pub fn money(val: impl Into<Option<f64>>) -> Self {
        Self::rounded(val.into(), 2)
    }
    /// Aliquota com 4 casas.
    pub fn rate(val: impl Into<Option<f64>>) -> Self {
        Self::rounded(val.into(), 4)
    }
    fn rounded(val: Option<f64>, decimals: usize) -> Self {
        let Some(v) = val else {
            return Self::nd();
        };
        if !v.is_finite() {
            return Self::nd();
        }
        let f = 10_f64.powi(decimals as i32);
        let r = (v * f).round() / f;
        Self::Num(if r == 0.0 { 0.0 } else { r })
    }
    pub fn num(&self) -> Option<f64> {
        match self {
            Self::Num(v) => Some(*v),
            _ => None,
        }
    }
    pub fn to_spill(&self) -> Result<f64, String> {
        match self {
            Self::Num(v) => Ok(*v),
            Self::Text(t) => Err(t.clone()),
        }
    }
    pub fn from_spill(v: Result<f64, String>) -> Self {
        match v {
            Ok(n) => Self::Num(n),
            Err(t) => Self::Text(t),
        }
    }
    pub fn cmp_key(&self) -> (u8, u64, &str) {
        match self {
            Self::Text(t) if t == INDEFINIDO => (0, 0, ""),
            Self::Num(v) => (1, v.to_bits(), ""),
            Self::Text(t) => (2, 0, t.as_str()),
        }
    }
}

impl ReceitaDate {
    pub fn from_opt(d: Option<NaiveDate>) -> Self {
        d.map_or_else(Self::nd, Self::Date)
    }
    pub fn to_spill(&self) -> Result<i32, String> {
        use chrono::Datelike;
        match self {
            Self::Date(d) => Ok(d.num_days_from_ce()),
            Self::Text(t) => Err(t.clone()),
        }
    }
    pub fn from_spill(v: Result<i32, String>) -> Self {
        match v {
            Ok(n) => NaiveDate::from_num_days_from_ce_opt(n).map_or_else(Self::nd, Self::Date),
            Err(t) => Self::Text(t),
        }
    }
    pub fn cmp_key(&self) -> (u8, u64, &str) {
        use chrono::Datelike;
        match self {
            Self::Text(t) if t == INDEFINIDO => (0, 0, ""),
            Self::Date(d) => (1, d.num_days_from_ce() as u64, ""),
            Self::Text(t) => (2, 0, t.as_str()),
        }
    }
}

/// Tipos de saida (CSV/XLSX) por classe de coluna.
#[macro_export]
macro_rules! receita_ty {
    (text) => {
        String
    };
    (int) => {
        $crate::ReceitaInt
    };
    (float) => {
        $crate::ReceitaFloat
    };
    (date) => {
        $crate::ReceitaDate
    };
}
/// Tipos binarios (postcard) por classe de coluna.
#[macro_export]
macro_rules! receita_spill_ty {
    (text) => { String };
    (int) => { Result<u64, String> };
    (float) => { Result<f64, String> };
    (date) => { Result<i32, String> };
}
#[macro_export]
macro_rules! receita_to_spill {
    ($v:expr, text) => {
        $v.clone()
    };
    ($v:expr, $k:ident) => {
        $v.to_spill()
    };
}
#[macro_export]
macro_rules! receita_from_spill {
    ($v:expr, text) => {
        $v
    };
    ($v:expr, int) => {
        $crate::ReceitaInt::from_spill($v)
    };
    ($v:expr, float) => {
        $crate::ReceitaFloat::from_spill($v)
    };
    ($v:expr, date) => {
        $crate::ReceitaDate::from_spill($v)
    };
}
#[macro_export]
macro_rules! receita_san {
    ($v:expr, text, $cs:expr, $ce:expr) => {
        $crate::SanitizeText::sanitize(&mut $v, $cs, $ce);
    };
    ($v:expr, $k:ident, $cs:expr, $ce:expr) => {{}};
}

/// Fonte unica das 56 colunas: gera struct de saida, espelho binario,
/// cabecalhos, conversoes e sanitizacao (Deep DRY, Mandamento 04).
#[macro_export]
macro_rules! receita_colunas {
    ($( $f:ident : $k:ident = $h:literal ),+ $(,)?) => {
        #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize, Iterable)]
        pub struct InfoReceita {
            $( #[serde(rename = $h)] pub $f: $crate::receita_ty!($k), )+
        }
        /// Cabecalhos oficiais na ordem declarada.
        pub static RECEITA_HEADERS: &[&str] = &[ $($h),+ ];
        /// Espelho binario para K-Way Merge Sort em disco (-b).
        #[derive(Debug, Clone, Serialize, Deserialize)]
        pub struct SpillReceita {
            $( pub $f: $crate::receita_spill_ty!($k), )+
        }
        impl From<&InfoReceita> for SpillReceita {
            fn from(r: &InfoReceita) -> Self {
                Self { $( $f: $crate::receita_to_spill!(r.$f, $k), )+ }
            }
        }
        impl From<SpillReceita> for InfoReceita {
            fn from(s: SpillReceita) -> Self {
                Self { $( $f: $crate::receita_from_spill!(s.$f, $k), )+ }
            }
        }
        impl $crate::SanitizeText for InfoReceita {
            fn sanitize(&mut self, collapse_spaces: bool, clean_escapes: bool) {
                $( $crate::receita_san!(self.$f, $k, collapse_spaces, clean_escapes); )+
            }
        }
        impl InfoExtension for InfoReceita {
            fn get_headers<'de>() -> &'static [&'static str]
            where Self: serde::Deserialize<'de> { RECEITA_HEADERS }
        }
        /// Projeção tipada para XLSX (data nativa do Excel), da MESMA lista de colunas.
        #[derive(Debug, Default, Clone, Serialize, Deserialize, Iterable)]
        pub struct ReceitaXlsx {
            $( #[serde(rename = $h)] pub $f: $crate::receita_xlsx_ty!($k), )+
        }
        impl From<&InfoReceita> for ReceitaXlsx {
            fn from(r: &InfoReceita) -> Self {
                Self { $( $f: $crate::receita_to_xlsx!(r.$f, $k), )+ }
            }
        }
        impl InfoExtension for ReceitaXlsx {
            fn get_headers<'de>() -> &'static [&'static str]
            where Self: serde::Deserialize<'de> { RECEITA_HEADERS }
        }

    };
}

receita_colunas! {
    cnpj_contribuinte: text = "CNPJ do Contribuinte : NF Item (Todos)",
    nome_contribuinte: text = "Nome do Contribuinte : NF Item (Todos)",
    entrada_saida: text = "Entrada/Saída : NF (Todos)",
    cpf_cnpj_participante: text = "CPF/CNPJ do Participante : NF (Todos)",
    nome_participante: text = "Nome do Participante : NF (Todos)",
    crt: int = "CRT : NF (Todos)",
    observacoes: text = "Observações : NF (Todos)",
    cte_rem_cnpj_comp: text = "CTe - Remetente das mercadorias transportadas: CNPJ/CPF de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes",
    cte_rem_cnpj_nfe: text = "CTe - Remetente das mercadorias transportadas: CNPJ/CPF de Conhecimento : ConhecimentoInformacaoNFe",
    cte_rem_nome_nfe: text = "CTe - Remetente das mercadorias transportadas: Nome de Conhecimento : ConhecimentoInformacaoNFe",
    cte_rem_mun_nfe: text = "CTe - Remetente das mercadorias transportadas: Município de Conhecimento : ConhecimentoInformacaoNFe",
    cte_papel_tomador_comp: text = "Descrição CTe - Indicador do 'papel' do tomador do serviço de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes",
    cte_papel_tomador_nfe: text = "Descrição CTe - Indicador do 'papel' do tomador do serviço de Conhecimento : ConhecimentoInformacaoNFe",
    cte_outro_tomador_comp: text = "CTe - Outro tipo de Tomador: CNPJ/CPF de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes",
    cte_outro_tomador_nfe: text = "CTe - Outro tipo de Tomador: CNPJ/CPF de Conhecimento : ConhecimentoInformacaoNFe",
    cte_uf_inicio: text = "CTe - UF do início da prestação de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes",
    cte_mun_inicio: text = "CTe - Nome do Município do início da prestação de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes",
    cte_uf_termino: text = "CTe - UF do término da prestação de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes",
    cte_mun_termino: text = "CTe - Nome do Município do término da prestação de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes",
    cte_dest_cnpj: text = "CTe - Informações do Destinatário do CT-e: CNPJ/CPF de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes",
    cte_dest_nome: text = "CTe - Informações do Destinatário do CT-e: Nome de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes",
    cte_local_entrega_nome: text = "CTe - Local de Entrega constante na Nota Fiscal: Nome de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes",
    desc_natureza_operacao: text = "Descrição da Natureza da Operação : NF Item (Todos)",
    cancelada: text = "Cancelada : NF (Todos)",
    registro_origem_item: text = "Registro de Origem do Item : NF Item (Todos)",
    nat_bc_credito_desc: text = "Natureza da Base de Cálculo do Crédito Descrição : NF Item (Todos)",
    modelo_descricao: text = "Modelo - Descrição : NF Item (Todos)",
    numero_nota: int = "Número da Nota : NF Item (Todos)",
    chave_nfe: text = "Chave da Nota Fiscal Eletrônica : NF Item (Todos)",
    inf_nfe_chave: text = "Inf. NFe - Chave de acesso da NF-e : ConhecimentoInformacaoNFe",
    cte_obs_gerais: text = "CTe - Observações Gerais de Conhecimento : ConhecimentoInformacaoNFe",
    dia_emissao: date = "Dia da Emissão : NF Item (Todos)",
    numero_di: int = "Número da DI : NF Item (Todos)",
    numero_item: int = "Número do Item : NF Item (Todos)",
    codigo_cfop: int = "Código CFOP : NF Item (Todos)",
    descricao_cfop: text = "Descrição CFOP : NF Item (Todos)",
    descricao_mercadoria: text = "Descrição da Mercadoria/Serviço : NF Item (Todos)",
    codigo_ncm: text = "Código NCM : NF Item (Todos)",
    descricao_ncm: text = "Descrição NCM : NF Item (Todos)",
    cofins_aliq: float = "COFINS: Alíquota ad valorem - Atributo : NF Item (Todos)",
    pis_aliq: float = "PIS: Alíquota ad valorem - Atributo : NF Item (Todos)",
    cst_cofins_desc: text = "CST COFINS Descrição : NF Item (Todos)",
    cst_pis_desc: text = "CST PIS Descrição : NF Item (Todos)",
    valor_total: float = "Valor Total : NF (Todos) SOMA",
    valor_nota_proporcional: float = "Valor da Nota Proporcional : NF Item (Todos) SOMA",
    valor_descontos: float = "Valor dos Descontos : NF Item (Todos) SOMA",
    valor_seguro: float = "Valor Seguro : NF (Todos) SOMA",
    cofins_valor: float = "COFINS: Valor do Tributo : NF Item (Todos) SOMA",
    pis_valor: float = "PIS: Valor do Tributo : NF Item (Todos) SOMA",
    ipi_valor: float = "IPI: Valor do Tributo : NF Item (Todos) SOMA",
    iss_bc: float = "ISS: Base de Cálculo : NF Item (Todos) SOMA",
    iss_valor: float = "ISS: Valor do Tributo : NF Item (Todos) SOMA",
    icms_aliquota: float = "ICMS: Alíquota : NF Item (Todos) NOISE OR",
    icms_bc: float = "ICMS: Base de Cálculo : NF Item (Todos) SOMA",
    icms_valor: float = "ICMS: Valor do Tributo : NF Item (Todos) SOMA",
    icms_st_valor: float = "ICMS por Substituição: Valor do Tributo : NF Item (Todos) SOMA",
}

// =============================================================================
// CONVERSÃO PÚBLICA EM PARALELO, CANONIZAÇÃO E ORDENAÇÃO
// =============================================================================

/// Converte uma fatia de [`InfoCte`] para o formato unificado da Receita Federal,
/// canonizando os nomes de contribuintes e participantes por CNPJ/CPF e ordenando
/// de forma determinística idêntica ao layout da Receita Federal (`2026-CTe-*.csv`).
pub fn ctes_to_receita(ctes: &[InfoCte], options: impl Into<ReceitaOptions>) -> Vec<InfoReceita> {
    let opts = options.into();
    let mut rows: Vec<InfoReceita> = ctes.par_iter().map(|cte| convert_cte(cte, opts)).collect();
    canonicalize_cte_names(&mut rows);
    sort_receita_rows(&mut rows);
    rows
}

/// Converte uma fatia de [`InfoNfe`] (preferencialmente ordenada por chave e item)
/// para o formato unificado da Receita Federal, gerando a linha sintética `Item 0`
/// sempre que uma NF-e possuir mais de um item e ordenando no padrão da Receita Federal.
pub fn nfes_to_receita(nfes: &[InfoNfe], options: impl Into<ReceitaOptions>) -> Vec<InfoReceita> {
    let opts = options.into();
    let chunks: Vec<&[InfoNfe]> = nfes
        .chunk_by(|a, b| a.nfe.is_some() && a.nfe == b.nfe)
        .collect();

    let mut rows: Vec<InfoReceita> = chunks
        .par_iter()
        .flat_map_iter(|chunk| convert_nfe_chunk(chunk, opts))
        .collect();

    sort_receita_rows(&mut rows);
    rows
}

/// Extrai `(cnpj_contribuinte, nome_contribuinte, cpf_cnpj_participante, nome_participante)` de um CT-e.
pub fn cte_contrib_and_part(cte: &InfoCte) -> (String, String, String, String) {
    let contrib_doc =
        first_non_empty_opt(&[cte.emitente_cnpj.as_deref(), cte.emitente_cpf.as_deref()]);
    let contrib_name = opt_str_or_nd(cte.emitente_nome.as_deref());
    let (part_doc, part_name) = match cte.tomador_codigo {
        Some(CodigoTomador::Remetente) => {
            doc_and_name(&cte.remetente_cnpj, &cte.remetente_cpf, &cte.remetente_nome)
        }
        Some(CodigoTomador::Expedidor) => {
            doc_and_name(&cte.expedidor_cnpj, &cte.expedidor_cpf, &cte.expedidor_nome)
        }
        Some(CodigoTomador::Recebedor) => {
            doc_and_name(&cte.recebedor_cnpj, &cte.recebedor_cpf, &cte.recebedor_nome)
        }
        Some(CodigoTomador::Destinatario) => doc_and_name(
            &cte.destinatario_cnpj,
            &cte.destinatario_cpf,
            &cte.destinatario_nome,
        ),
        Some(CodigoTomador::Outros) | None => {
            doc_and_name(&cte.tomador_cnpj, &cte.tomador_cpf, &cte.tomador_nome)
        }
    };
    (contrib_doc, contrib_name, part_doc, part_name)
}

/// Contabiliza votos de nomes para canonicalização (usado pelo motor out-of-core).
pub fn vote_cte_names(
    cte: &InfoCte,
    collapse_spaces: bool,
    clean_escapes: bool,
    contrib_votes: &mut HashMap<String, HashMap<String, usize>>,
    part_votes: &mut HashMap<String, HashMap<String, usize>>,
) {
    let (contrib_doc, mut contrib_name, part_doc, mut part_name) = cte_contrib_and_part(cte);
    contrib_name.sanitize(collapse_spaces, clean_escapes);
    part_name.sanitize(collapse_spaces, clean_escapes);
    if contrib_doc != INDEFINIDO && contrib_name != INDEFINIDO {
        *contrib_votes
            .entry(contrib_doc)
            .or_default()
            .entry(contrib_name)
            .or_insert(0) += 1;
    }
    if part_doc != INDEFINIDO && part_name != INDEFINIDO {
        *part_votes
            .entry(part_doc)
            .or_default()
            .entry(part_name)
            .or_insert(0) += 1;
    }
}

/// Registra um voto único por documento (`chave`) para associação `(documento -> nome)`.
fn record_name_vote<'a>(
    counts: &mut HashMap<&'a str, HashMap<&'a str, usize>>,
    seen: &mut HashSet<(&'a str, &'a str)>,
    chave: &'a str,
    doc: &'a str,
    name: &'a str,
) {
    if doc != INDEFINIDO && name != INDEFINIDO && seen.insert((chave, doc)) {
        *counts.entry(doc).or_default().entry(name).or_insert(0) += 1;
    }
}

/// Resolve o nome canônico mais frequente por CNPJ/CPF (desempate por maior comprimento, depois lexicográfico).
pub fn resolve_canonical_map<K>(counts: HashMap<K, HashMap<K, usize>>) -> HashMap<String, String>
where
    K: AsRef<str> + Eq + std::hash::Hash,
{
    counts
        .into_iter()
        .filter_map(|(doc, name_map)| {
            let best = name_map
                .into_iter()
                .max_by(|(n1, c1), (n2, c2)| {
                    c1.cmp(c2)
                        .then_with(|| n1.as_ref().len().cmp(&n2.as_ref().len()))
                        .then_with(|| n2.as_ref().cmp(n1.as_ref()))
                })?
                .0;
            Some((doc.as_ref().to_string(), best.as_ref().to_string()))
        })
        .collect()
}

/// Unifica `nome_contribuinte` e `nome_participante` em CT-es por CNPJ/CPF,
/// replicando o cadastro de contribuintes/participantes da Receita Federal enquanto
/// preserva os nomes originais do XML nas colunas de conhecimento (`ConhecimentoInformacaoNFe` / `Destinatário`).
fn canonicalize_cte_names(rows: &mut [InfoReceita]) {
    let mut contrib_counts: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
    let mut part_counts: HashMap<&str, HashMap<&str, usize>> = HashMap::new();
    let mut seen_contribs = HashSet::new();
    let mut seen_parts = HashSet::new();

    for r in rows.iter() {
        record_name_vote(
            &mut contrib_counts,
            &mut seen_contribs,
            &r.chave_nfe,
            &r.cnpj_contribuinte,
            &r.nome_contribuinte,
        );
        record_name_vote(
            &mut part_counts,
            &mut seen_parts,
            &r.chave_nfe,
            &r.cpf_cnpj_participante,
            &r.nome_participante,
        );
    }

    let contrib_map = resolve_canonical_map(contrib_counts);
    let part_map = resolve_canonical_map(part_counts);

    for r in rows.iter_mut() {
        if r.nome_contribuinte == INDEFINIDO
            && let Some(canonical) = contrib_map.get(&r.cnpj_contribuinte)
        {
            r.nome_contribuinte = canonical.clone();
        }
        if r.nome_participante == INDEFINIDO
            && let Some(canonical) = part_map.get(&r.cpf_cnpj_participante)
        {
            r.nome_participante = canonical.clone();
        }
    }
}

/// Campos de ordenacao compartilhados entre `InfoReceita` e `SpillReceita` (Single Source of Truth).
#[macro_export]
macro_rules! receita_cmp_fields {
    ($txt:ident, $scl:ident) => {
        $txt!(cnpj_contribuinte);
        $txt!(nome_contribuinte);
        $txt!(entrada_saida);
        $txt!(cpf_cnpj_participante);
        $txt!(nome_participante);
        $scl!(crt);
        $txt!(observacoes);
        $txt!(cte_rem_cnpj_comp);
        $txt!(cte_rem_cnpj_nfe);
        $txt!(cte_rem_nome_nfe);
        $txt!(cte_rem_mun_nfe);
        $txt!(cte_papel_tomador_comp);
        $txt!(cte_papel_tomador_nfe);
        $txt!(cte_outro_tomador_comp);
        $txt!(cte_outro_tomador_nfe);
        $txt!(cte_uf_inicio);
        $txt!(cte_mun_inicio);
        $txt!(cte_uf_termino);
        $txt!(cte_mun_termino);
        $txt!(cte_dest_cnpj);
        $txt!(cte_dest_nome);
        $txt!(cte_local_entrega_nome);
        $txt!(desc_natureza_operacao);
        $txt!(cancelada);
        $txt!(registro_origem_item);
        $txt!(modelo_descricao);
        $scl!(numero_nota);
        $txt!(chave_nfe);
        $scl!(numero_item);
    };
}

/// Compara dois registros no padrao oficial da Receita Federal (`<N/D>` primeiro).
/// Chave de ordenacao: campos cadastrais + numero da nota + chave + numero do item.
pub fn compare_receita_rows(a: &InfoReceita, b: &InfoReceita) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    #[inline]
    fn norm(s: &str) -> &str {
        if s == INDEFINIDO { "" } else { s }
    }
    macro_rules! txt {
        ($f:ident) => {{
            let o = norm(&a.$f).cmp(norm(&b.$f));
            if o != Ordering::Equal {
                return o;
            }
        }};
    }
    macro_rules! scalar {
        ($f:ident) => {{
            let o = a.$f.cmp_key().cmp(&b.$f.cmp_key());
            if o != Ordering::Equal {
                return o;
            }
        }};
    }
    receita_cmp_fields!(txt, scalar);
    Ordering::Equal
}

/// Ordena registros [`InfoReceita`] em paralelo utilizando [`compare_receita_rows`].
pub fn sort_receita_rows(rows: &mut [InfoReceita]) {
    rows.par_sort_by(compare_receita_rows);
}

// =============================================================================
// LÓGICA DE TRANSFORMAÇÃO: CT-e
// =============================================================================

pub fn convert_cte_to_receita(cte: &InfoCte, options: impl Into<ReceitaOptions>) -> InfoReceita {
    convert_cte(cte, options.into())
}

fn convert_cte(cte: &InfoCte, options: ReceitaOptions) -> InfoReceita {
    let papel = match cte.tomador_codigo {
        Some(CodigoTomador::Remetente) => "Remetente",
        Some(CodigoTomador::Expedidor) => "Expedidor",
        Some(CodigoTomador::Recebedor) => "Recebedor",
        Some(CodigoTomador::Destinatario) => "Destinatário",
        Some(CodigoTomador::Outros) => "Outros",
        None => INDEFINIDO,
    }
    .to_string();

    let (cnpj_contribuinte, nome_contribuinte, part_doc, part_nome) = cte_contrib_and_part(cte);

    let outro_tomador = if cte.tomador_codigo == Some(CodigoTomador::Outros) {
        first_non_empty_opt(&[cte.tomador_cnpj.as_deref(), cte.tomador_cpf.as_deref()])
    } else {
        INDEFINIDO.to_string()
    };

    let (rem_doc, rem_nome) =
        doc_and_name(&cte.remetente_cnpj, &cte.remetente_cpf, &cte.remetente_nome);
    let rem_mun = opt_str_or_nd(cte.remetente_ender_municipio.as_deref());

    let (dest_doc, dest_nome) = doc_and_name(
        &cte.destinatario_cnpj,
        &cte.destinatario_cpf,
        &cte.destinatario_nome,
    );

    let uf_inicio = opt_str_or_nd(cte.uf_inicio.as_deref());
    let mun_inicio = opt_str_or_nd(cte.mun_inicio.as_deref());
    let uf_termino = opt_str_or_nd(cte.uf_termino.as_deref());
    let mun_termino = opt_str_or_nd(cte.mun_termino.as_deref());

    let cfop = opt_display_or_nd(cte.cfop);
    let desc_cfop = lookup_cfop_desc(&cfop).to_string();
    let is_entrada = cfop_is_entrada(&cfop);

    let inf_nfe_chave = format_cte_linked_keys(cte, options.diversos);
    let cte_obs_gerais = opt_str_or_nd(cte.obs_gerais.as_deref());

    let valor_total_str = ReceitaFloat::money(cte.valor_total);
    let aliq_icms = cte.aliq_icms.map(|a| a / 100.0);

    InfoReceita {
        cnpj_contribuinte,
        nome_contribuinte,
        entrada_saida: if is_entrada { "Entrada" } else { "Saída" }.to_string(),
        cpf_cnpj_participante: part_doc,
        nome_participante: part_nome,
        crt: ReceitaInt::from_opt(cte.emitente_crt),
        observacoes: INDEFINIDO.to_string(),
        cte_rem_cnpj_comp: rem_doc.clone(),
        cte_rem_cnpj_nfe: rem_doc,
        cte_rem_nome_nfe: rem_nome,
        cte_rem_mun_nfe: rem_mun,
        cte_papel_tomador_comp: papel.clone(),
        cte_papel_tomador_nfe: papel,
        cte_outro_tomador_comp: outro_tomador.clone(),
        cte_outro_tomador_nfe: outro_tomador,
        cte_uf_inicio: uf_inicio,
        cte_mun_inicio: mun_inicio,
        cte_uf_termino: uf_termino,
        cte_mun_termino: mun_termino,
        cte_dest_cnpj: dest_doc,
        cte_dest_nome: dest_nome,
        cte_local_entrega_nome: opt_str_or_nd(cte.local_entrega_nome.as_deref()),
        desc_natureza_operacao: opt_str_or_nd(cte.nat_operacao.as_deref()),
        cancelada: format_cancelada(cte.cancelado.as_deref()),
        registro_origem_item: cte.doc_tipo.clone(),
        nat_bc_credito_desc: INDEFINIDO.to_string(),
        modelo_descricao: match cte.doc_tipo.as_str() {
            "GTVe" => "Guia de Transporte de Valores Eletrônica GTV-e",
            "CTeSimp" => "Conhecimento de Transporte Eletrônico Simplificado CT-e",
            "CTeOS" => "Conhecimento de Transporte Eletrônico para Outros Serviços CT-e OS",
            _ => "Conhecimento de Transporte Eletrônico CT-e",
        }
        .to_string(),
        numero_nota: ReceitaInt::from_opt(cte.numero_da_nota),
        chave_nfe: opt_str_or_nd(cte.cte.as_deref()),
        inf_nfe_chave,
        cte_obs_gerais,
        dia_emissao: ReceitaDate::from_opt(cte.data_emissao),
        numero_di: ReceitaInt::nd(),
        numero_item: ReceitaInt::Num(1),
        codigo_cfop: ReceitaInt::parse(&cfop),
        descricao_cfop: desc_cfop,
        descricao_mercadoria: INDEFINIDO.to_string(),
        codigo_ncm: INDEFINIDO.to_string(),
        descricao_ncm: INDEFINIDO.to_string(),
        cofins_aliq: ReceitaFloat::rate(cte.aliq_cofins),
        pis_aliq: ReceitaFloat::rate(cte.aliq_pis),
        cst_cofins_desc: INDEFINIDO.to_string(),
        cst_pis_desc: INDEFINIDO.to_string(),
        valor_total: valor_total_str.clone(),
        valor_nota_proporcional: valor_total_str,
        valor_descontos: ReceitaFloat::nd(),
        valor_seguro: ReceitaFloat::nd(),
        cofins_valor: ReceitaFloat::money(cte.v_cofins),
        pis_valor: ReceitaFloat::money(cte.v_pis),
        ipi_valor: ReceitaFloat::money(cte.v_ipi),
        iss_bc: ReceitaFloat::money(cte.v_bc_iss),
        iss_valor: ReceitaFloat::money(cte.v_iss),
        icms_aliquota: ReceitaFloat::rate(aliq_icms),
        icms_bc: ReceitaFloat::money(cte.v_bc_icms),
        icms_valor: ReceitaFloat::money(cte.v_icms),
        icms_st_valor: ReceitaFloat::money(cte.v_icms_st),
    }
}

fn format_cte_linked_keys(cte: &InfoCte, diversos: bool) -> String {
    let mut all_keys: BTreeSet<String> = cte
        .get_correlated_nfes()
        .into_iter()
        .chain(cte.nfes.iter().cloned())
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .collect();

    if diversos {
        return match all_keys.len() {
            0 => INDEFINIDO.to_string(),
            1 => all_keys
                .into_iter()
                .next()
                .unwrap_or_else(|| INDEFINIDO.to_string()),
            _ => DIVERSOS.to_string(),
        };
    }

    all_keys.extend(
        cte.get_correlated_ctes()
            .into_iter()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty()),
    );
    if let Some(own) = cte.cte.as_deref().map(str::trim) {
        all_keys.remove(own);
    }

    if all_keys.is_empty() {
        INDEFINIDO.to_string()
    } else {
        all_keys.into_iter().collect::<Vec<_>>().join(", ")
    }
}

fn format_nfe_linked_keys(nfe: &InfoNfe, diversos: bool) -> String {
    if diversos {
        return INDEFINIDO.to_string();
    }

    let mut all_keys: BTreeSet<String> = nfe
        .ctes
        .iter()
        .chain(nfe.nfes_relacionadas.iter())
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .collect();

    if let Some(own) = nfe.nfe.as_deref().map(str::trim) {
        all_keys.remove(own);
    }

    if all_keys.is_empty() {
        INDEFINIDO.to_string()
    } else {
        all_keys.into_iter().collect::<Vec<_>>().join(", ")
    }
}

// =============================================================================
// LÓGICA DE TRANSFORMAÇÃO: NF-e (Item 0 + Itens 1..N)
// =============================================================================

struct ParsedNfeItem {
    numero_item: ReceitaInt,
    numero_di: ReceitaInt,
    cfop: ReceitaInt,
    desc_cfop: String,
    nat_bc_credito_desc: String,
    descricao: String,
    ncm: String,
    desc_ncm: String,
    cofins_aliq: ReceitaFloat,
    pis_aliq: ReceitaFloat,
    cst_cofins_desc: String,
    cst_pis_desc: String,
    valor_total_nfe: Option<f64>,
    valor_proporcional: Option<f64>,
    valor_desconto: Option<f64>,
    valor_seguro: Option<f64>,
    valor_cofins: Option<f64>,
    valor_pis: Option<f64>,
    valor_ipi: Option<f64>,
    bc_iss: Option<f64>,
    valor_iss: Option<f64>,
    aliq_icms: Option<f64>,
    bc_icms: Option<f64>,
    valor_icms: Option<f64>,
    valor_icms_st: Option<f64>,
}

/// Calcula o valor base do item segundo det/vItem ou a composicao VB01-10/W16-10.
pub fn nfe_item_vb01_base(item: &InfoNfe) -> f64 {
    item.v_item_total.unwrap_or_else(|| {
        (item.v_prod.unwrap_or(0.0) - item.v_desc.unwrap_or(0.0)
            + item.v_frete.unwrap_or(0.0)
            + item.v_seg.unwrap_or(0.0)
            + item.v_outro.unwrap_or(0.0)
            + item.v_ipi.unwrap_or(0.0)
            + item.v_icms_st.unwrap_or(0.0))
        .max(0.0)
    })
}

/// Calcula o valor proporcional de cada item de uma NF-e seguindo a prioridade oficial.
pub fn nfe_chunk_proportional_values(chunk: &[InfoNfe]) -> Vec<f64> {
    let multi_item = chunk.len() > 1;
    let total_vb01: f64 = chunk.iter().map(nfe_item_vb01_base).sum();

    chunk
        .iter()
        .map(|item| {
            let valor_total_itens = item.valor_total_itens.unwrap_or(0.0);
            let valor_item = item.v_prod.unwrap_or(0.0);
            let item_base = nfe_item_vb01_base(item);
            match item.valor_total_nfe {
                Some(v_nf) if !multi_item => v_nf,
                Some(v_nf) if total_vb01 > 0.0 => {
                    if (total_vb01 - v_nf).abs() <= 0.02 {
                        item_base
                    } else {
                        item_base * (v_nf / total_vb01)
                    }
                }
                Some(v_nf) if valor_total_itens > 0.0 => valor_item * (v_nf / valor_total_itens),
                Some(v_nf) => v_nf,
                None => item_base,
            }
        })
        .collect()
}

pub fn convert_nfe_chunk_to_receita(
    chunk: &[InfoNfe],
    options: impl Into<ReceitaOptions>,
) -> Vec<InfoReceita> {
    convert_nfe_chunk(chunk, options.into())
}

fn convert_nfe_chunk(chunk: &[InfoNfe], options: ReceitaOptions) -> Vec<InfoReceita> {
    let Some(first_nfe) = chunk.first() else {
        return Vec::new();
    };

    let cnpj_contribuinte = first_non_empty_opt(&[
        first_nfe.emitente_cnpj.as_deref(),
        first_nfe.emitente_cpf.as_deref(),
    ]);
    let nome_contribuinte = opt_str_or_nd(first_nfe.emitente_nome.as_deref());
    let cpf_cnpj_participante = first_non_empty_opt(&[
        first_nfe.destinatario_cnpj.as_deref(),
        first_nfe.destinatario_cpf.as_deref(),
    ]);
    let nome_participante = opt_str_or_nd(first_nfe.destinatario_nome.as_deref());
    let crt = ReceitaInt::from_opt(first_nfe.emitente_crt);
    let observacoes = build_nfe_observacoes(
        first_nfe.info_adic_fisco.as_deref(),
        first_nfe.info_adic_contribuinte.as_deref(),
    );

    let first_cfop = opt_display_or_nd(first_nfe.cfop);
    let is_entrada = match first_nfe.tp_nf.as_deref().map(str::trim) {
        Some("0") => true,
        Some("1") => false,
        _ => cfop_is_entrada(&first_cfop),
    };
    let entrada_saida = if is_entrada { "Entrada" } else { "Saída" }.to_string();

    let desc_natureza_operacao = opt_str_or_nd(first_nfe.nat_operacao.as_deref());
    let cancelada = format_cancelada(first_nfe.cancelado.as_deref());
    let modelo_descricao = match first_nfe.modelo.as_deref().map(str::trim) {
        Some("65") => "Nota Fiscal de Consumidor Eletrônica",
        _ => "Nota Fiscal Eletrônica",
    }
    .to_string();
    let numero_nota = ReceitaInt::from_opt(first_nfe.numero_da_nota);
    let chave_nfe = opt_str_or_nd(first_nfe.nfe.as_deref());
    let dia_emissao = ReceitaDate::from_opt(first_nfe.data_emissao);

    let multi_item = chunk.len() > 1;
    let prop_values = nfe_chunk_proportional_values(chunk);

    let parsed_items: Vec<ParsedNfeItem> = chunk
        .iter()
        .zip(prop_values)
        .enumerate()
        .map(|(idx, (item, valor_proporcional))| {
            let cfop = opt_display_or_nd(item.cfop);
            let desc_cfop = lookup_cfop_desc(&cfop).to_string();

            let ncm_digits = item
                .ncm
                .as_deref()
                .map(|s| s.remove_non_digits())
                .unwrap_or_default();
            let ncm = if ncm_digits.is_empty() {
                INDEFINIDO.to_string()
            } else {
                ncm_digits
            };

            let cst_cofins = opt_display_or_nd(item.cst_cofins);
            let cst_pis = opt_display_or_nd(item.cst_pis);
            let nat_bc_credito_desc = lookup_natureza_bc_desc(&cfop, &cst_pis)
                .or_else(|| lookup_natureza_bc_desc(&cfop, &cst_cofins))
                .unwrap_or(INDEFINIDO)
                .to_string();

            let valor_total_nfe = item.valor_total_nfe;
            let tem_valor_item = item.valor_total_nfe.is_some()
                || item.v_item_total.is_some()
                || item.v_prod.is_some();

            let numero_item = item.n_item.map_or_else(
                || ReceitaInt::Num((idx + 1) as u64),
                |n| ReceitaInt::Num(n as u64),
            );

            ParsedNfeItem {
                numero_item,
                numero_di: ReceitaInt::from_opt(item.n_di),
                cfop: ReceitaInt::parse(&cfop),
                desc_cfop,
                nat_bc_credito_desc,
                descricao: opt_str_or_nd(item.descricao.as_deref()),
                desc_ncm: lookup_ncm_desc(&ncm).to_string(),
                ncm,
                cofins_aliq: ReceitaFloat::rate(item.aliq_cofins),
                pis_aliq: ReceitaFloat::rate(item.aliq_pis),
                cst_cofins_desc: lookup_cst_pis_cofins_desc(&cst_cofins, is_entrada).to_string(),
                cst_pis_desc: lookup_cst_pis_cofins_desc(&cst_pis, is_entrada).to_string(),
                valor_total_nfe,
                valor_proporcional: tem_valor_item.then_some(valor_proporcional),
                valor_desconto: item.v_desc,
                valor_seguro: item.v_seg,
                valor_cofins: item.v_cofins,
                valor_pis: item.v_pis,
                valor_ipi: item.v_ipi,
                bc_iss: item.v_bc_iss,
                valor_iss: item.v_iss,
                aliq_icms: item.aliq_icms.map(|a| a / 100.0),
                bc_icms: item.v_bc_icms,
                valor_icms: item.v_icms,
                valor_icms_st: item.v_icms_st,
            }
        })
        .collect();

    let base_row = InfoReceita {
        cnpj_contribuinte,
        nome_contribuinte,
        entrada_saida,
        cpf_cnpj_participante,
        nome_participante,
        crt,
        observacoes,
        cte_rem_cnpj_comp: INDEFINIDO.to_string(),
        cte_rem_cnpj_nfe: INDEFINIDO.to_string(),
        cte_rem_nome_nfe: INDEFINIDO.to_string(),
        cte_rem_mun_nfe: INDEFINIDO.to_string(),
        cte_papel_tomador_comp: INDEFINIDO.to_string(),
        cte_papel_tomador_nfe: INDEFINIDO.to_string(),
        cte_outro_tomador_comp: INDEFINIDO.to_string(),
        cte_outro_tomador_nfe: INDEFINIDO.to_string(),
        cte_uf_inicio: INDEFINIDO.to_string(),
        cte_mun_inicio: INDEFINIDO.to_string(),
        cte_uf_termino: INDEFINIDO.to_string(),
        cte_mun_termino: INDEFINIDO.to_string(),
        cte_dest_cnpj: INDEFINIDO.to_string(),
        cte_dest_nome: INDEFINIDO.to_string(),
        cte_local_entrega_nome: INDEFINIDO.to_string(),
        desc_natureza_operacao,
        cancelada,
        registro_origem_item: "NFe".to_string(),
        nat_bc_credito_desc: INDEFINIDO.to_string(),
        modelo_descricao,
        numero_nota,
        chave_nfe,
        inf_nfe_chave: format_nfe_linked_keys(first_nfe, options.diversos),
        cte_obs_gerais: INDEFINIDO.to_string(),
        dia_emissao,
        numero_di: ReceitaInt::nd(),
        ..Default::default()
    };

    let mut out = Vec::with_capacity(parsed_items.len() + usize::from(multi_item));

    if multi_item {
        let total_nfe = parsed_items
            .iter()
            .filter_map(|p| p.valor_total_nfe)
            .find(|&v| v > 0.0)
            .or_else(|| parsed_items.iter().filter_map(|p| p.valor_total_nfe).next())
            .or_else(|| {
                parsed_items
                    .iter()
                    .filter_map(|p| p.valor_proporcional)
                    .reduce(|a, b| a + b)
            });

        let ncm_col = collapse_or_diversos(parsed_items.iter().map(|p| p.ncm.as_str()));
        let desc_ncm_col = if ncm_col == DIVERSOS {
            DIVERSOS.to_string()
        } else {
            collapse_or_diversos(parsed_items.iter().map(|p| p.desc_ncm.as_str()))
        };

        out.push(InfoReceita {
            nat_bc_credito_desc: collapse_or_diversos(
                parsed_items.iter().map(|p| p.nat_bc_credito_desc.as_str()),
            ),
            numero_di: ReceitaInt::collapse(parsed_items.iter().map(|p| &p.numero_di)),
            numero_item: ReceitaInt::Num(0),
            codigo_cfop: ReceitaInt::collapse(parsed_items.iter().map(|p| &p.cfop)),
            descricao_cfop: collapse_or_diversos(parsed_items.iter().map(|p| p.desc_cfop.as_str())),
            descricao_mercadoria: collapse_or_diversos(
                parsed_items.iter().map(|p| p.descricao.as_str()),
            ),
            codigo_ncm: ncm_col,
            descricao_ncm: desc_ncm_col,
            cofins_aliq: ReceitaFloat::collapse(parsed_items.iter().map(|p| &p.cofins_aliq)),
            pis_aliq: ReceitaFloat::collapse(parsed_items.iter().map(|p| &p.pis_aliq)),
            cst_cofins_desc: collapse_or_diversos(
                parsed_items.iter().map(|p| p.cst_cofins_desc.as_str()),
            ),
            cst_pis_desc: collapse_or_diversos(
                parsed_items.iter().map(|p| p.cst_pis_desc.as_str()),
            ),
            valor_total: ReceitaFloat::money(total_nfe),
            valor_nota_proporcional: ReceitaFloat::money(0.0),
            valor_descontos: ReceitaFloat::nd(),
            valor_seguro: ReceitaFloat::nd(),
            cofins_valor: ReceitaFloat::nd(),
            pis_valor: ReceitaFloat::nd(),
            ipi_valor: ReceitaFloat::nd(),
            iss_bc: ReceitaFloat::nd(),
            iss_valor: ReceitaFloat::nd(),
            icms_aliquota: ReceitaFloat::nd(),
            icms_bc: ReceitaFloat::nd(),
            icms_valor: ReceitaFloat::nd(),
            icms_st_valor: ReceitaFloat::nd(),
            ..base_row.clone()
        });
    }

    for item in parsed_items {
        let valor_total_row = if multi_item {
            Some(0.0)
        } else {
            item.valor_proporcional
        };

        out.push(InfoReceita {
            nat_bc_credito_desc: item.nat_bc_credito_desc,
            numero_di: item.numero_di,
            numero_item: item.numero_item,
            codigo_cfop: item.cfop,
            descricao_cfop: item.desc_cfop,
            descricao_mercadoria: item.descricao,
            codigo_ncm: item.ncm,
            descricao_ncm: item.desc_ncm,
            cofins_aliq: item.cofins_aliq,
            pis_aliq: item.pis_aliq,
            cst_cofins_desc: item.cst_cofins_desc,
            cst_pis_desc: item.cst_pis_desc,
            valor_total: ReceitaFloat::money(valor_total_row),
            valor_nota_proporcional: ReceitaFloat::money(item.valor_proporcional),
            valor_descontos: ReceitaFloat::money(item.valor_desconto),
            valor_seguro: ReceitaFloat::money(item.valor_seguro),
            cofins_valor: ReceitaFloat::money(item.valor_cofins),
            pis_valor: ReceitaFloat::money(item.valor_pis),
            ipi_valor: ReceitaFloat::money(item.valor_ipi),
            iss_bc: ReceitaFloat::money(item.bc_iss),
            iss_valor: ReceitaFloat::money(item.valor_iss),
            icms_aliquota: ReceitaFloat::rate(item.aliq_icms),
            icms_bc: ReceitaFloat::money(item.bc_icms),
            icms_valor: ReceitaFloat::money(item.valor_icms),
            icms_st_valor: ReceitaFloat::money(item.valor_icms_st),
            ..base_row.clone()
        });
    }

    out
}

fn build_nfe_observacoes(fisco: Option<&str>, contrib: Option<&str>) -> String {
    let fisco = fisco
        .map(crate::strip_line_breaks)
        .filter(|s| !s.is_empty());
    let contrib = contrib
        .map(crate::strip_line_breaks)
        .filter(|s| !s.is_empty());

    match (fisco, contrib) {
        (Some(f), Some(c)) => format!("Informações do fisco: {f} Informações do contribuinte: {c}"),
        (Some(f), None) => format!("Informações do fisco: {f}"),
        (None, Some(c)) => format!("Informações do contribuinte: {c}"),
        (None, None) => INDEFINIDO.to_string(),
    }
}

// =============================================================================
// HELPERS DE FORMATAÇÃO E AGREGAÇÃO (DRY)
// =============================================================================

#[inline]
fn opt_str_or_nd(opt: Option<&str>) -> String {
    opt.map(crate::strip_line_breaks)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| INDEFINIDO.to_string())
}

#[inline]
fn first_non_empty_opt(opts: &[Option<&str>]) -> String {
    opts.iter()
        .flatten()
        .map(|s| crate::strip_line_breaks(s))
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| INDEFINIDO.to_string())
}

#[inline]
fn opt_display_or_nd<T: fmt::Display>(opt: Option<T>) -> String {
    opt.map_or_else(|| INDEFINIDO.to_string(), |v| v.to_string())
}

#[inline]
fn doc_and_name(
    cnpj: &Option<String>,
    cpf: &Option<String>,
    name: &Option<String>,
) -> (String, String) {
    (
        first_non_empty_opt(&[cnpj.as_deref(), cpf.as_deref()]),
        opt_str_or_nd(name.as_deref()),
    )
}

/// Agrupa uma sequência de strings retornando o valor comum caso todas coincidam,
/// ou `*DIVERSOS*` caso existam divergências.
pub fn collapse_or_diversos<'a, I>(mut iter: I) -> String
where
    I: Iterator<Item = &'a str>,
{
    let Some(first) = iter.next() else {
        return INDEFINIDO.to_string();
    };
    if iter.all(|item| item == first) {
        first.to_string()
    } else {
        DIVERSOS.to_string()
    }
}

#[inline]
fn format_cancelada(cancelado: Option<&str>) -> String {
    if cancelado.is_some_and(|s| s.trim().eq_ignore_ascii_case("Sim")) {
        "Sim".to_string()
    } else {
        "Não".to_string()
    }
}

#[inline]
fn cfop_is_entrada(cfop: &str) -> bool {
    cfop.trim()
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '1' | '2' | '3'))
}

// =============================================================================
// TESTES UNITÁRIOS
// =============================================================================

#[cfg(test)]
mod tests_receita {
    use super::*;

    #[test]
    fn test_tipos_nativos_serializam_sem_texto() {
        // CSV/XLSX: escalares nativos; <N/D> e *DIVERSOS* preservados como texto.
        assert_eq!(serde_json::to_string(&ReceitaInt::Num(3)).unwrap(), "3");
        assert_eq!(
            serde_json::to_string(&ReceitaFloat::money(1234.56)).unwrap(),
            "1234.56"
        );
        assert_eq!(serde_json::to_string(&ReceitaInt::nd()).unwrap(), "\"\"");
        assert_eq!(ReceitaFloat::rate(0.12).num(), Some(0.12));
        assert_eq!(ReceitaFloat::money(100.00000000000001).num(), Some(100.0));
        assert_eq!(ReceitaInt::from_opt(Some(3u8)).num(), Some(3));
        assert_eq!(ReceitaInt::from_opt(None::<u8>).text(), "");
        assert_eq!(ReceitaInt::parse("5102").num(), Some(5102));
        assert_eq!(ReceitaInt::parse("*DIVERSOS*").text(), "*DIVERSOS*");
        assert_eq!(
            ReceitaDate::from_opt(NaiveDate::from_ymd_opt(2024, 5, 17)).to_string(),
            "17/05/2024"
        );
        assert_eq!(ReceitaDate::from_opt(None).text(), "");
    }

    #[test]
    fn test_spill_receita_roundtrip_postcard() {
        // Regressão: postcard não suporta untagged; o espelho binário garante o round-trip.
        let row = InfoReceita {
            crt: ReceitaInt::Num(3),
            numero_nota: ReceitaInt::Num(241884),
            numero_item: ReceitaInt::Num(1),
            codigo_cfop: ReceitaInt::parse("5932"),
            numero_di: ReceitaInt::nd(),
            dia_emissao: ReceitaDate::from_opt(NaiveDate::from_ymd_opt(2024, 1, 31)),
            valor_total: ReceitaFloat::money(211.04),
            icms_aliquota: ReceitaFloat::rate(0.20),
            cofins_aliq: ReceitaFloat::Text("*DIVERSOS*".to_string()),
            nome_contribuinte: "TRANSPORTADORA MODELO LOGISTICA LTDA".to_string(),
            ..Default::default()
        };
        let spill = SpillReceita::from(&row);
        let bytes = postcard::to_stdvec(&spill).unwrap();
        let back: SpillReceita = postcard::from_bytes(&bytes).unwrap();
        assert_eq!(InfoReceita::from(back), row);
    }

    #[test]
    fn test_headers_56_e_limites() {
        let h = InfoReceita::get_headers();
        assert_eq!(h.len(), 56);
        assert_eq!(h[0], "CNPJ do Contribuinte : NF Item (Todos)");
        assert_eq!(h[28], "Chave da Nota Fiscal Eletrônica : NF Item (Todos)");
        assert_eq!(
            h[55],
            "ICMS por Substituição: Valor do Tributo : NF Item (Todos) SOMA"
        );
    }

    #[test]
    fn test_collapse_tipado() {
        let a = ReceitaFloat::rate(0.65);
        let b = ReceitaFloat::rate(0.65);
        let c = ReceitaFloat::rate(1.30);
        assert_eq!(ReceitaFloat::collapse([&a, &b].into_iter()), a);
        assert_eq!(
            ReceitaFloat::collapse([&a, &c].into_iter()).text(),
            "*DIVERSOS*"
        );
        assert_eq!(ReceitaInt::collapse(std::iter::empty()).text(), "");
        assert_eq!(collapse_or_diversos(["5405", "5405"].into_iter()), "5405");
        assert_eq!(
            collapse_or_diversos(["5102", "5405"].into_iter()),
            "*DIVERSOS*"
        );
    }

    fn cte_base() -> InfoCte {
        InfoCte {
            emitente_cnpj: Some("11.111.111/0001-91".to_string()),
            emitente_nome: Some("TRANSPORTADORA MODELO LOGISTICA LTDA".to_string()),
            emitente_crt: Some(3),
            cte: Some("35240111111111000191570040002418841864663964".to_string()),
            numero_da_nota: Some(241884),
            cfop: Some(5932),
            data_emissao: NaiveDate::from_ymd_opt(2024, 1, 31),
            valor_total: Some(211.04),
            v_bc_icms: Some(211.04),
            aliq_icms: Some(20.0),
            v_icms: Some(42.21),
            ..Default::default()
        }
    }

    #[test]
    fn test_cte_tipado_preserva_icms_outra_uf_e_nome_historico() {
        let r = &ctes_to_receita(&[cte_base()], false)[0];
        assert_eq!(r.crt.num(), Some(3));
        assert_eq!(r.numero_nota.num(), Some(241884));
        assert_eq!(r.numero_item.num(), Some(1));
        assert_eq!(r.codigo_cfop.num(), Some(5932));
        assert_eq!(r.numero_di.text(), "");
        assert_eq!(r.icms_bc.num(), Some(211.04));
        assert_eq!(r.icms_aliquota.num(), Some(0.20));
        assert_eq!(r.icms_valor.num(), Some(42.21));
        assert_eq!(r.valor_total.num(), Some(211.04));
        assert_eq!(r.nome_contribuinte, "TRANSPORTADORA MODELO LOGISTICA LTDA");
        assert_eq!(r.dia_emissao.to_string(), "31/01/2024");
        assert_eq!(r.codigo_ncm, "");
    }

    #[test]
    fn test_cte_sem_inf_nfe_retém_dados_de_conhecimento() {
        let mut c = cte_base();
        c.remetente_cnpj = Some("22.222.222/0002-91".to_string());
        c.remetente_nome = Some("REMETENTE MODELO SA".to_string());
        c.remetente_ender_municipio = Some("MARACANAU".to_string());
        c.tomador_codigo = Some(CodigoTomador::Remetente);
        c.obs_gerais = Some("Complementar do CT-e".to_string());
        let r = &ctes_to_receita(&[c], true)[0];
        assert_eq!(r.cte_rem_cnpj_nfe, "22.222.222/0002-91");
        assert_eq!(r.cte_rem_nome_nfe, "REMETENTE MODELO SA");
        assert_eq!(r.cte_rem_mun_nfe, "MARACANAU");
        assert_eq!(r.cte_papel_tomador_nfe, "Remetente");
        assert_eq!(r.cte_obs_gerais, "Complementar do CT-e");
        assert_eq!(r.inf_nfe_chave, "");
    }

    fn nfe_itens() -> [InfoNfe; 2] {
        let base = InfoNfe {
            emitente_cnpj: Some("33.333.333/0013-91".to_string()),
            emitente_crt: Some(3),
            nfe: Some("35250533333333001391550010001321681637262329".to_string()),
            numero_da_nota: Some(132168),
            valor_total_nfe: Some(412.34),
            valor_total_itens: Some(400.0),
            ..Default::default()
        };
        [
            InfoNfe {
                n_item: Some(1),
                cfop: Some(5102),
                ncm: Some("7326.90.90".to_string()),
                v_prod: Some(100.0),
                v_icms_st: Some(12.34),
                aliq_pis: Some(0.65),
                aliq_cofins: Some(3.0),
                ..base.clone()
            },
            InfoNfe {
                n_item: Some(2),
                cfop: Some(5405),
                ncm: Some("3208.20.19".to_string()),
                v_prod: Some(300.0),
                aliq_pis: Some(1.30),
                aliq_cofins: Some(6.0),
                ..base
            },
        ]
    }

    #[test]
    fn test_nfe_multi_item_zero_e_tipos() {
        let res = nfes_to_receita(&nfe_itens(), false);
        assert_eq!(res.len(), 3);
        assert_eq!(res[0].numero_item.num(), Some(0));
        assert_eq!(res[0].valor_total.num(), Some(412.34));
        assert_eq!(res[0].valor_nota_proporcional.num(), Some(0.0));
        assert_eq!(res[0].codigo_cfop.text(), "*DIVERSOS*");
        assert_eq!(res[0].pis_aliq.text(), "*DIVERSOS*");
        assert_eq!(res[0].cofins_aliq.text(), "*DIVERSOS*");
        assert_eq!(res[1].numero_item.num(), Some(1));
        assert_eq!(res[1].valor_nota_proporcional.num(), Some(112.34));
        assert_eq!(res[1].icms_st_valor.num(), Some(12.34));
        assert_eq!(res[1].pis_aliq.num(), Some(0.65));
        assert_eq!(res[1].cofins_aliq.num(), Some(3.0));
        assert_eq!(res[1].codigo_ncm, "73269090");
        assert_eq!(res[2].valor_nota_proporcional.num(), Some(300.0));
    }

    #[test]
    fn test_ordenacao_nd_primeiro_e_numerica() {
        let mut a = cte_base();
        let mut b = cte_base();
        a.numero_da_nota = Some(9);
        b.numero_da_nota = Some(10);
        a.cte = Some("1".repeat(44));
        b.cte = Some("2".repeat(44));
        let rows = ctes_to_receita(&[b, a], false);
        assert_eq!(rows[0].numero_nota.num(), Some(9));
        assert_eq!(rows[1].numero_nota.num(), Some(10));
        let mut sem_crt = cte_base();
        sem_crt.emitente_crt = None;
        let rows = ctes_to_receita(&[cte_base(), sem_crt], false);
        assert_eq!(rows[0].crt.text(), "");
    }

    #[test]
    fn test_diversos_vs_correlacoes() {
        let k1 = "35260122222222000291550010018611891935989130".to_string();
        let k2 = "35260122222222000291550010018611901935989131".to_string();
        let mut c = cte_base();
        c.nfes_vinculados = vec![k1.clone()];
        c.nfes = vec![k1.clone(), k2.clone()];
        assert_eq!(
            ctes_to_receita(std::slice::from_ref(&c), true)[0].inf_nfe_chave,
            "*DIVERSOS*"
        );
        assert_eq!(
            ctes_to_receita(&[c], false)[0].inf_nfe_chave,
            format!("{k1}, {k2}")
        );
    }

    #[test]
    fn test_vb01_10_com_vdesc_voutro_e_icms61() {
        let xml = r#"<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
<NFe><infNFe Id="NFe35250144444444000191550010000004331080076504" versao="4.00">
<ide><nNF>433</nNF><dhEmi>2025-01-28T13:30:00-03:00</dhEmi><tpNF>1</tpNF></ide>
<emit><CNPJ>44444444000191</CNPJ><xNome>ADEGA MODELO</xNome><CRT>1</CRT></emit>
<det nItem="1"><prod><xProd>ITEM 1</xProd><NCM>16023210</NCM><CFOP>5102</CFOP><vProd>89.00</vProd><vDesc>15.10</vDesc><vOutro>24.10</vOutro></prod><imposto><ICMS><ICMS61><orig>0</orig><CST>61</CST><vICMSMonoRet>151.44</vICMSMonoRet></ICMS61></ICMS></imposto></det>
<det nItem="2"><prod><xProd>ITEM 2</xProd><NCM>20041000</NCM><CFOP>5102</CFOP><vProd>38.00</vProd></prod><imposto><ICMS><ICMSSN102><orig>0</orig><CSOSN>102</CSOSN></ICMSSN102></ICMS></imposto></det>
<det nItem="3"><prod><xProd>ITEM 3</xProd><NCM>22021000</NCM><CFOP>5403</CFOP><vProd>40.00</vProd></prod><imposto><ICMS><ICMSSN102><orig>0</orig><CSOSN>102</CSOSN></ICMSSN102></ICMS></imposto><vItem>40.00</vItem></det>
<total><ICMSTot><vProd>167.00</vProd><vDesc>15.10</vDesc><vOutro>24.10</vOutro><vNF>176.00</vNF></ICMSTot></total>
<transp><modFrete>9</modFrete></transp>
</infNFe></NFe>
<protNFe versao="4.00"><infProt><chNFe>35250144444444000191550010000004331080076504</chNFe><cStat>100</cStat></infProt></protNFe>
</nfeProc>"#;
        let p: crate::xml_structs::nfe::NfeProc = quick_xml::de::from_str(xml).unwrap();
        let rec = nfes_to_receita(&p.get_infos(), false);
        assert_eq!(rec[0].numero_item.num(), Some(0));
        assert_eq!(rec[1].valor_nota_proporcional.num(), Some(98.0));
        assert_eq!(rec[1].icms_valor.text(), "");
        assert_eq!(rec[2].valor_nota_proporcional.num(), Some(38.0));
        assert_eq!(rec[3].valor_nota_proporcional.num(), Some(40.0));
    }

    #[test]
    fn test_regressao_cte_icms_outra_uf_7pct_nome_historico() {
        // Dados reais auditados no XML original (parser independente).
        let xml = r#"<cteProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte">
<CTe><infCte Id="CTe15231255555555000191570010002216911002293061" versao="4.00">
<ide><CFOP>6352</CFOP><nCT>221691</nCT><dhEmi>2023-12-05T10:00:00-03:00</dhEmi><xMunIni>Indaiatuba</xMunIni></ide>
<emit><xNome>TRANSPORTADORA EXEMPLO NORTE LTDA</xNome><CRT>3</CRT></emit>
<rem><enderReme><xMun>Indaiatuba</xMun><UF>SP</UF></enderReme></rem>
<vPrest><vTPrest>115.35</vTPrest><vRec>115.35</vRec></vPrest>
<imp><ICMS><ICMSOutraUF><CST>90</CST><vBCOutraUF>115.35</vBCOutraUF><pICMSOutraUF>7.00</pICMSOutraUF><vICMSOutraUF>8.07</vICMSOutraUF></ICMSOutraUF></ICMS></imp>
</infCte></CTe>
<protCTe versao="4.00"><infProt><chCTe>15231255555555000191570010002216911002293061</chCTe><cStat>100</cStat></infProt></protCTe>
</cteProc>"#;
        let p: crate::xml_structs::cte::CteProc = quick_xml::de::from_str(xml).unwrap();
        let r = &ctes_to_receita(&[p.get_info()], true)[0];
        assert_eq!(r.icms_bc.num(), Some(115.35));
        assert_eq!(r.icms_aliquota.num(), Some(0.07));
        assert_eq!(r.icms_valor.num(), Some(8.07));
        assert_eq!(r.nome_contribuinte, "TRANSPORTADORA EXEMPLO NORTE LTDA");
        assert_eq!(r.cte_rem_mun_nfe, "INDAIATUBA");
        assert_eq!(r.cte_mun_inicio, "Indaiatuba");
        assert_eq!(r.inf_nfe_chave, "");
    }

    #[test]
    fn test_sanitizacao_apenas_texto() {
        let mut r = InfoReceita {
            cte_obs_gerais: "Linha 1\r\nLinha  2\tFim".to_string(),
            crt: ReceitaInt::Num(3),
            valor_total: ReceitaFloat::money(10.0),
            ..Default::default()
        };
        r.sanitize(false, false);
        assert_eq!(r.cte_obs_gerais, "Linha 1 Linha  2 Fim");
        r.sanitize(true, true);
        assert_eq!(r.cte_obs_gerais, "Linha 1 Linha 2 Fim");
        assert_eq!(r.crt.num(), Some(3));
        assert_eq!(r.valor_total.num(), Some(10.0));
    }

    #[test]
    fn test_receita_xlsx_projeta_data_nativa_e_preserva_escalars() {
        // Regressão: CSV mantém DD/MM/YYYY textual; XLSX recebe data nativa.
        let row = InfoReceita {
            crt: ReceitaInt::Num(3),
            dia_emissao: ReceitaDate::from_opt(NaiveDate::from_ymd_opt(2024, 1, 31)),
            valor_total: ReceitaFloat::money(211.04),
            numero_di: ReceitaInt::nd(),
            ..Default::default()
        };
        let x = ReceitaXlsx::from(&row);
        assert_eq!(x.dia_emissao.0, NaiveDate::from_ymd_opt(2024, 1, 31));
        assert_eq!(x.crt.num(), Some(3));
        assert_eq!(x.valor_total.num(), Some(211.04));
        assert_eq!(x.numero_di.text(), "");
        assert_eq!(ReceitaXlsx::get_headers().len(), 56);
        assert_eq!(
            serde_json::to_string(&row.dia_emissao).unwrap(),
            "\"31/01/2024\""
        );
        assert_eq!(ReceitaDate::from_opt(None).as_naive_date(), None);
    }

    #[test]
    fn test_nfe_multi_item_com_ipi_e_item_base_parcial() {
        let base = InfoNfe {
            emitente_cnpj: Some("11.111.111/0001-91".to_string()),
            emitente_crt: Some(3),
            nfe: Some("31240411111111000191550020000000011000000011".to_string()),
            numero_da_nota: Some(1),
            valor_total_nfe: Some(155.0),
            valor_total_itens: Some(150.0),
            ..Default::default()
        };
        let itens = [
            InfoNfe {
                n_item: Some(1),
                cfop: Some(6101),
                v_prod: Some(100.0),
                v_ipi: Some(3.25),
                v_item_total: Some(103.25),
                ..base.clone()
            },
            InfoNfe {
                n_item: Some(2),
                cfop: Some(6101),
                v_prod: Some(50.0),
                v_ipi: Some(1.75),
                v_item_total: None,
                ..base
            },
        ];
        let rows = nfes_to_receita(&itens, false);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].numero_item.num(), Some(0));
        assert_eq!(rows[0].valor_total.num(), Some(155.0));
        assert_eq!(rows[1].valor_nota_proporcional.num(), Some(103.25));
        assert_eq!(rows[2].valor_nota_proporcional.num(), Some(51.75));
    }

    #[test]
    fn test_mandamento_02_receita_ausente_vs_zero_real() {
        assert_eq!(ReceitaFloat::money(None).text(), "");
        assert_eq!(ReceitaFloat::money(Some(0.0)).num(), Some(0.0));
        assert_eq!(ReceitaFloat::rate(None).text(), "");
        assert_eq!(ReceitaFloat::rate(Some(0.0)).num(), Some(0.0));

        let xml = r#"<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
<NFe><infNFe Id="NFe35260111111111000191550010000000011000000011" versao="4.00">
<ide><nNF>1</nNF><dhEmi>2026-01-10T09:00:00-03:00</dhEmi><tpNF>1</tpNF></ide>
<emit><CNPJ>11111111000191</CNPJ><xNome>EMPRESA TESTE</xNome><CRT>3</CRT></emit>
<det nItem="1">
  <prod><xProd>PRODUTO TESTE</xProd><CFOP>5102</CFOP><vProd>100.00</vProd><vDesc>0.00</vDesc></prod>
  <imposto><ICMS><ICMS40><orig>0</orig><CST>40</CST></ICMS40></ICMS></imposto>
</det>
<total><ICMSTot><vProd>100.00</vProd><vNF>100.00</vNF></ICMSTot></total>
<transp><modFrete>0</modFrete></transp>
</infNFe></NFe>
<protNFe versao="4.00"><infProt><chNFe>35260111111111000191550010000000011000000011</chNFe><cStat>100</cStat></infProt></protNFe>
</nfeProc>"#;
        let p: crate::xml_structs::nfe::NfeProc = quick_xml::de::from_str(xml).unwrap();
        let rec = nfes_to_receita(&p.get_infos(), false);
        assert_eq!(rec[0].valor_descontos.num(), Some(0.0));
        assert_eq!(rec[0].icms_bc.text(), "");
        assert_eq!(rec[0].icms_aliquota.text(), "");
        assert_eq!(rec[0].icms_valor.text(), "");
        assert_eq!(rec[0].codigo_ncm, "");
    }
}
