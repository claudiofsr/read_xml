//! # Transformação para o Layout Padrão da Receita Federal (56 Colunas)
//!
//! Converte [`InfoCte`] e [`InfoNfe`] em [`DocsFiscais`], a única struct usada no CSV,
//! no XLSX e no spill binário (`-b`).
//!
//! Informação ausente é `None` (célula vazia). Colunas que consolidam itens
//! divergentes recebem `*DIVERSOS*`.

use chrono::NaiveDate;
use claudiofsr_lib::StrExtension;
use rayon::prelude::*;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::{
    cmp::Ordering,
    collections::{BTreeSet, HashMap, HashSet},
};
use struct_iterable::Iterable;

use crate::{
    InfoExtension, SanitizeText, lookup_cfop_desc, lookup_cst_pis_cofins_desc,
    lookup_natureza_bc_desc, lookup_ncm_desc,
    xml_structs::{cte::InfoCte, nfe::InfoNfe, tomador::CodigoTomador},
};

/// Retorno das tabelas de consulta (CFOP, CST, NCM) para código desconhecido.
/// Em [`DocsFiscais`] a ausência é sempre `None`.
pub const INDEFINIDO: &str = "";
const DIVERSOS: &str = "*DIVERSOS*";
const FORMATO_DATA: &str = "%d/%m/%Y";

/// Opções de geração do layout padrão da Receita Federal.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ReceitaOptions {
    /// `--diversos`: `*DIVERSOS*` em CT-es com múltiplas NF-es e vazio em NF-es.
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
        Self::new(diversos)
    }
}

// Tipos de coluna.
//
// Formatos legíveis (CSV, XLSX, JSON) recebem o valor puro. O spill binário
// (postcard) usa a representação nativa, sem ambiguidade na leitura.

/// Coluna numérica que pode consolidar itens divergentes.
/// A ordem das variantes define a ordenação: números antes de `*DIVERSOS*`.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Eq, Ord, Serialize, Deserialize)]
#[serde(remote = "Self")]
pub enum Valor<T> {
    Unico(T),
    Diversos,
}

impl<T: Serialize> Serialize for Valor<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !serializer.is_human_readable() {
            return Valor::serialize(self, serializer);
        }
        match self {
            Self::Unico(valor) => valor.serialize(serializer),
            Self::Diversos => serializer.serialize_str(DIVERSOS),
        }
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Valor<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Legivel<T> {
            Unico(T),
            Texto(String),
        }

        if !deserializer.is_human_readable() {
            return Valor::deserialize(deserializer);
        }
        match Legivel::deserialize(deserializer)? {
            Legivel::Unico(valor) => Ok(Self::Unico(valor)),
            Legivel::Texto(texto) if texto == DIVERSOS => Ok(Self::Diversos),
            Legivel::Texto(texto) => Err(D::Error::custom(format!("valor inválido: {texto}"))),
        }
    }
}

/// Data de emissão: `DD/MM/AAAA` em texto ou data nativa do Excel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DataEmissao {
    pub data: NaiveDate,
    nativa_excel: bool,
}

impl From<NaiveDate> for DataEmissao {
    fn from(data: NaiveDate) -> Self {
        Self {
            data,
            nativa_excel: false,
        }
    }
}

impl Serialize for DataEmissao {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !serializer.is_human_readable() {
            self.data.serialize(serializer)
        } else if self.nativa_excel {
            rust_xlsxwriter::serialize_datetime_to_excel(self.data, serializer)
        } else {
            serializer.collect_str(&self.data.format(FORMATO_DATA))
        }
    }
}

impl<'de> Deserialize<'de> for DataEmissao {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if !deserializer.is_human_readable() {
            return NaiveDate::deserialize(deserializer).map(Self::from);
        }
        let texto = String::deserialize(deserializer)?;
        NaiveDate::parse_from_str(&texto, FORMATO_DATA)
            .map(Self::from)
            .map_err(D::Error::custom)
    }
}

/// Linha do layout da Receita Federal (56 colunas).
///
/// A ordem de declaração dos campos é a ordem oficial das colunas e os
/// cabeçalhos vêm dos `serde(rename)`.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize, Iterable)]
pub struct DocsFiscais {
    #[serde(rename = "CNPJ do Contribuinte : NF Item (Todos)")]
    pub contribuinte_cnpj: Option<String>,
    #[serde(rename = "Nome do Contribuinte : NF Item (Todos)")]
    pub contribuinte_nome: Option<String>,
    #[serde(rename = "Entrada/Saída : NF (Todos)")]
    pub entrada_ou_saida: String,
    #[serde(rename = "CPF/CNPJ do Participante : NF (Todos)")]
    pub participante_cnpj: Option<String>,
    #[serde(rename = "Nome do Participante : NF (Todos)")]
    pub participante_nome: Option<String>,
    #[serde(rename = "CRT : NF (Todos)")]
    pub regime_tributario: Option<u64>,
    #[serde(rename = "Observações : NF (Todos)")]
    pub observacoes: Option<String>,
    #[serde(
        rename = "CTe - Remetente das mercadorias transportadas: CNPJ/CPF de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes"
    )]
    pub remetente_cnpj1: Option<String>,
    #[serde(
        rename = "CTe - Remetente das mercadorias transportadas: CNPJ/CPF de Conhecimento : ConhecimentoInformacaoNFe"
    )]
    pub remetente_cnpj2: Option<String>,
    #[serde(
        rename = "CTe - Remetente das mercadorias transportadas: Nome de Conhecimento : ConhecimentoInformacaoNFe"
    )]
    pub remetente_nome: Option<String>,
    #[serde(
        rename = "CTe - Remetente das mercadorias transportadas: Município de Conhecimento : ConhecimentoInformacaoNFe"
    )]
    pub remetente_municipio: Option<String>,
    #[serde(
        rename = "Descrição CTe - Indicador do 'papel' do tomador do serviço de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes"
    )]
    pub tomador_papel1: Option<String>,
    #[serde(
        rename = "Descrição CTe - Indicador do 'papel' do tomador do serviço de Conhecimento : ConhecimentoInformacaoNFe"
    )]
    pub tomador_papel2: Option<String>,
    #[serde(
        rename = "CTe - Outro tipo de Tomador: CNPJ/CPF de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes"
    )]
    pub tomador_cnpj1: Option<String>,
    #[serde(
        rename = "CTe - Outro tipo de Tomador: CNPJ/CPF de Conhecimento : ConhecimentoInformacaoNFe"
    )]
    pub tomador_cnpj2: Option<String>,
    #[serde(
        rename = "CTe - UF do início da prestação de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes"
    )]
    pub inicio_estado: Option<String>,
    #[serde(
        rename = "CTe - Nome do Município do início da prestação de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes"
    )]
    pub inicio_municipio: Option<String>,
    #[serde(
        rename = "CTe - UF do término da prestação de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes"
    )]
    pub termino_estado: Option<String>,
    #[serde(
        rename = "CTe - Nome do Município do término da prestação de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes"
    )]
    pub termino_municipio: Option<String>,
    #[serde(
        rename = "CTe - Informações do Destinatário do CT-e: CNPJ/CPF de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes"
    )]
    pub destinatario_cnpj: Option<String>,
    #[serde(
        rename = "CTe - Informações do Destinatário do CT-e: Nome de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes"
    )]
    pub destinatario_nome: Option<String>,
    #[serde(
        rename = "CTe - Local de Entrega constante na Nota Fiscal: Nome de Conhecimento : ConhecimentoValoresPrestacaoServico-Componentes"
    )]
    pub local_entrega: Option<String>,
    #[serde(rename = "Descrição da Natureza da Operação : NF Item (Todos)")]
    pub descricao_natureza: Option<String>,
    #[serde(rename = "Cancelada : NF (Todos)")]
    pub cancelada: String,
    #[serde(rename = "Registro de Origem do Item : NF Item (Todos)")]
    pub origem: String,
    #[serde(rename = "Natureza da Base de Cálculo do Crédito Descrição : NF Item (Todos)")]
    pub natureza_bc: Option<String>,
    #[serde(rename = "Modelo - Descrição : NF Item (Todos)")]
    pub modelo: String,
    #[serde(rename = "Número da Nota : NF Item (Todos)")]
    pub num_doc: Option<u64>,
    #[serde(rename = "Chave da Nota Fiscal Eletrônica : NF Item (Todos)")]
    pub chave: Option<String>,
    #[serde(rename = "Inf. NFe - Chave de acesso da NF-e : ConhecimentoInformacaoNFe")]
    pub chave_de_acesso: Option<String>,
    #[serde(rename = "CTe - Observações Gerais de Conhecimento : ConhecimentoInformacaoNFe")]
    pub observacoes_gerais: Option<String>,
    #[serde(rename = "Dia da Emissão : NF Item (Todos)")]
    pub dia_emissao: Option<DataEmissao>,
    #[serde(rename = "Número da DI : NF Item (Todos)")]
    pub numero_di: Option<Valor<u64>>,
    #[serde(rename = "Número do Item : NF Item (Todos)")]
    pub numero_item: Option<u64>,
    #[serde(rename = "Código CFOP : NF Item (Todos)")]
    pub cfop: Option<Valor<u64>>,
    #[serde(rename = "Descrição CFOP : NF Item (Todos)")]
    pub descricao_cfop: Option<String>,
    #[serde(rename = "Descrição da Mercadoria/Serviço : NF Item (Todos)")]
    pub descricao_mercadoria: Option<String>,
    #[serde(rename = "Código NCM : NF Item (Todos)")]
    pub ncm: Option<String>,
    #[serde(rename = "Descrição NCM : NF Item (Todos)")]
    pub descricao_ncm: Option<String>,
    #[serde(rename = "COFINS: Alíquota ad valorem - Atributo : NF Item (Todos)")]
    pub aliq_cofins: Option<Valor<f64>>,
    #[serde(rename = "PIS: Alíquota ad valorem - Atributo : NF Item (Todos)")]
    pub aliq_pis: Option<Valor<f64>>,
    #[serde(rename = "CST COFINS Descrição : NF Item (Todos)")]
    pub cst_descricao_cofins: Option<String>,
    #[serde(rename = "CST PIS Descrição : NF Item (Todos)")]
    pub cst_descricao_pis: Option<String>,
    #[serde(rename = "Valor Total : NF (Todos) SOMA")]
    pub valor_total: Option<f64>,
    #[serde(rename = "Valor da Nota Proporcional : NF Item (Todos) SOMA")]
    pub valor_item: Option<f64>,
    #[serde(rename = "Valor dos Descontos : NF Item (Todos) SOMA")]
    pub valor_desconto: Option<f64>,
    #[serde(rename = "Valor Seguro : NF (Todos) SOMA")]
    pub valor_seguro: Option<f64>,
    #[serde(rename = "COFINS: Valor do Tributo : NF Item (Todos) SOMA")]
    pub valor_cofins: Option<f64>,
    #[serde(rename = "PIS: Valor do Tributo : NF Item (Todos) SOMA")]
    pub valor_pis: Option<f64>,
    #[serde(rename = "IPI: Valor do Tributo : NF Item (Todos) SOMA")]
    pub valor_ipi: Option<f64>,
    #[serde(rename = "ISS: Base de Cálculo : NF Item (Todos) SOMA")]
    pub valor_bc_iss: Option<f64>,
    #[serde(rename = "ISS: Valor do Tributo : NF Item (Todos) SOMA")]
    pub valor_iss: Option<f64>,
    #[serde(rename = "ICMS: Alíquota : NF Item (Todos) NOISE OR")]
    pub aliq_icms: Option<Valor<f64>>,
    #[serde(rename = "ICMS: Base de Cálculo : NF Item (Todos) SOMA")]
    pub valor_bc_icms: Option<f64>,
    #[serde(rename = "ICMS: Valor do Tributo : NF Item (Todos) SOMA")]
    pub valor_icms: Option<f64>,
    #[serde(rename = "ICMS por Substituição: Valor do Tributo : NF Item (Todos) SOMA")]
    pub valor_icms_sub: Option<f64>,
}

impl InfoExtension for DocsFiscais {}

impl DocsFiscais {
    /// Prepara a linha para o XLSX, com a data de emissão nativa do Excel.
    pub fn para_excel(mut self) -> Self {
        if let Some(emissao) = &mut self.dia_emissao {
            emissao.nativa_excel = true;
        }
        self
    }
}

impl SanitizeText for DocsFiscais {
    fn sanitize(&mut self, collapse_spaces: bool, clean_escapes: bool) {
        for texto in [
            &mut self.entrada_ou_saida,
            &mut self.cancelada,
            &mut self.origem,
            &mut self.modelo,
        ] {
            texto.sanitize(collapse_spaces, clean_escapes);
        }

        for campo in [
            &mut self.contribuinte_cnpj,
            &mut self.contribuinte_nome,
            &mut self.participante_cnpj,
            &mut self.participante_nome,
            &mut self.observacoes,
            &mut self.remetente_cnpj1,
            &mut self.remetente_cnpj2,
            &mut self.remetente_nome,
            &mut self.remetente_municipio,
            &mut self.tomador_papel1,
            &mut self.tomador_papel2,
            &mut self.tomador_cnpj1,
            &mut self.tomador_cnpj2,
            &mut self.inicio_estado,
            &mut self.inicio_municipio,
            &mut self.termino_estado,
            &mut self.termino_municipio,
            &mut self.destinatario_cnpj,
            &mut self.destinatario_nome,
            &mut self.local_entrega,
            &mut self.descricao_natureza,
            &mut self.natureza_bc,
            &mut self.chave,
            &mut self.chave_de_acesso,
            &mut self.observacoes_gerais,
            &mut self.descricao_cfop,
            &mut self.descricao_mercadoria,
            &mut self.ncm,
            &mut self.descricao_ncm,
            &mut self.cst_descricao_cofins,
            &mut self.cst_descricao_pis,
        ] {
            campo.sanitize(collapse_spaces, clean_escapes);
            campo.take_if(|texto| texto.is_empty());
        }
    }
}

// Conversão pública em paralelo, canonização e ordenação.

/// Converte CT-es, canoniza nomes por CNPJ/CPF e ordena no padrão da Receita Federal.
pub fn ctes_to_receita(ctes: &[InfoCte], options: impl Into<ReceitaOptions>) -> Vec<DocsFiscais> {
    let options = options.into();
    let mut rows: Vec<DocsFiscais> = ctes
        .par_iter()
        .map(|cte| convert_cte_to_receita(cte, options))
        .collect();
    canonicalize_cte_names(&mut rows);
    sort_receita_rows(&mut rows);
    rows
}

/// Converte NF-es (agrupadas por chave), com a linha sintética `Item 0` nas
/// notas de vários itens, e ordena no padrão da Receita Federal.
pub fn nfes_to_receita(nfes: &[InfoNfe], options: impl Into<ReceitaOptions>) -> Vec<DocsFiscais> {
    let options = options.into();
    let chunks: Vec<&[InfoNfe]> = nfes
        .chunk_by(|a, b| a.nfe.is_some() && a.nfe == b.nfe)
        .collect();

    let mut rows: Vec<DocsFiscais> = chunks
        .par_iter()
        .flat_map_iter(|chunk| convert_nfe_chunk_to_receita(chunk, options))
        .collect();

    sort_receita_rows(&mut rows);
    rows
}

/// `(cnpj_contribuinte, nome_contribuinte, cnpj_participante, nome_participante)`.
type Partes = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn doc_ou_fallback(
    cnpj: &Option<String>,
    cpf: &Option<String>,
    nome: &Option<String>,
    fallback: impl FnOnce() -> (Option<String>, Option<String>),
) -> (Option<String>, Option<String>) {
    let par = doc_e_nome(cnpj, cpf, nome);
    if par.0.is_some() || par.1.is_some() {
        par
    } else {
        fallback()
    }
}

fn cte_contrib_and_part(cte: &InfoCte) -> Partes {
    let fallback_toma = || doc_e_nome(&cte.tomador_cnpj, &cte.tomador_cpf, &cte.tomador_nome);
    let (participante_doc, participante_nome) = match cte.tomador_codigo {
        Some(CodigoTomador::Remetente) => doc_ou_fallback(
            &cte.remetente_cnpj,
            &cte.remetente_cpf,
            &cte.remetente_nome,
            fallback_toma,
        ),
        Some(CodigoTomador::Expedidor) => doc_ou_fallback(
            &cte.expedidor_cnpj,
            &cte.expedidor_cpf,
            &cte.expedidor_nome,
            fallback_toma,
        ),
        Some(CodigoTomador::Recebedor) => doc_ou_fallback(
            &cte.recebedor_cnpj,
            &cte.recebedor_cpf,
            &cte.recebedor_nome,
            fallback_toma,
        ),
        Some(CodigoTomador::Destinatario) => doc_ou_fallback(
            &cte.destinatario_cnpj,
            &cte.destinatario_cpf,
            &cte.destinatario_nome,
            fallback_toma,
        ),
        Some(CodigoTomador::Outros) | None => fallback_toma(),
    };
    let (contribuinte_doc, contribuinte_nome) =
        doc_e_nome(&cte.emitente_cnpj, &cte.emitente_cpf, &cte.emitente_nome);

    (
        contribuinte_doc,
        contribuinte_nome,
        participante_doc,
        participante_nome,
    )
}

/// Contabiliza votos de nomes para canonização (motor out-of-core).
pub fn vote_cte_names(
    cte: &InfoCte,
    collapse_spaces: bool,
    clean_escapes: bool,
    contrib_votes: &mut HashMap<String, HashMap<String, usize>>,
    part_votes: &mut HashMap<String, HashMap<String, usize>>,
) {
    let (contrib_doc, contrib_nome, part_doc, part_nome) = cte_contrib_and_part(cte);

    for (votes, doc, nome) in [
        (contrib_votes, contrib_doc, contrib_nome),
        (part_votes, part_doc, part_nome),
    ] {
        if let (Some(doc), Some(mut nome)) = (doc, nome) {
            nome.sanitize(collapse_spaces, clean_escapes);
            if !nome.is_empty() {
                *votes.entry(doc).or_default().entry(nome).or_insert(0) += 1;
            }
        }
    }
}

/// Registra um voto único por documento (`chave`) para `(CNPJ/CPF -> nome)`.
fn record_name_vote<'a>(
    counts: &mut HashMap<&'a str, HashMap<&'a str, usize>>,
    seen: &mut HashSet<(Option<&'a str>, &'a str)>,
    chave: Option<&'a str>,
    doc: Option<&'a str>,
    nome: Option<&'a str>,
) {
    if let (Some(doc), Some(nome)) = (doc, nome)
        && seen.insert((chave, doc))
    {
        *counts.entry(doc).or_default().entry(nome).or_insert(0) += 1;
    }
}

/// Nome mais frequente por CNPJ/CPF (desempate: maior comprimento, depois lexicográfico).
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

/// Preenche os nomes ausentes de contribuinte e participante pelo CNPJ/CPF.
pub fn aplicar_nomes_canonicos(
    row: &mut DocsFiscais,
    contribuintes: &HashMap<String, String>,
    participantes: &HashMap<String, String>,
) {
    for (nome, doc, mapa) in [
        (
            &mut row.contribuinte_nome,
            &row.contribuinte_cnpj,
            contribuintes,
        ),
        (
            &mut row.participante_nome,
            &row.participante_cnpj,
            participantes,
        ),
    ] {
        if nome.is_none() {
            *nome = doc.as_ref().and_then(|doc| mapa.get(doc)).cloned();
        }
    }
}

fn canonicalize_cte_names(rows: &mut [DocsFiscais]) {
    let cap = rows.len().min(65_536);
    let mut contrib_counts = HashMap::with_capacity(cap / 4 + 16);
    let mut part_counts = HashMap::with_capacity(cap / 4 + 16);
    let mut seen_contribs = HashSet::with_capacity(cap);
    let mut seen_parts = HashSet::with_capacity(cap);

    for r in rows.iter() {
        record_name_vote(
            &mut contrib_counts,
            &mut seen_contribs,
            r.chave.as_deref(),
            r.contribuinte_cnpj.as_deref(),
            r.contribuinte_nome.as_deref(),
        );
        record_name_vote(
            &mut part_counts,
            &mut seen_parts,
            r.chave.as_deref(),
            r.participante_cnpj.as_deref(),
            r.participante_nome.as_deref(),
        );
    }

    let contribuintes = resolve_canonical_map(contrib_counts);
    let participantes = resolve_canonical_map(part_counts);

    for r in rows.iter_mut() {
        aplicar_nomes_canonicos(r, &contribuintes, &participantes);
    }
}

/// Colunas que definem a ordem oficial; `None` vem primeiro.
type ChaveOrdenacao<'a> = (
    [Option<&'a str>; 5],
    Option<u64>,
    [Option<&'a str>; 20],
    Option<u64>,
    Option<&'a str>,
    Option<u64>,
);

fn chave_ordenacao(r: &DocsFiscais) -> ChaveOrdenacao<'_> {
    (
        [
            r.contribuinte_cnpj.as_deref(),
            r.contribuinte_nome.as_deref(),
            Some(&r.entrada_ou_saida),
            r.participante_cnpj.as_deref(),
            r.participante_nome.as_deref(),
        ],
        r.regime_tributario,
        [
            r.observacoes.as_deref(),
            r.remetente_cnpj1.as_deref(),
            r.remetente_cnpj2.as_deref(),
            r.remetente_nome.as_deref(),
            r.remetente_municipio.as_deref(),
            r.tomador_papel1.as_deref(),
            r.tomador_papel2.as_deref(),
            r.tomador_cnpj1.as_deref(),
            r.tomador_cnpj2.as_deref(),
            r.inicio_estado.as_deref(),
            r.inicio_municipio.as_deref(),
            r.termino_estado.as_deref(),
            r.termino_municipio.as_deref(),
            r.destinatario_cnpj.as_deref(),
            r.destinatario_nome.as_deref(),
            r.local_entrega.as_deref(),
            r.descricao_natureza.as_deref(),
            Some(&r.cancelada),
            Some(&r.origem),
            Some(&r.modelo),
        ],
        r.num_doc,
        r.chave.as_deref(),
        r.numero_item,
    )
}

/// Compara dois registros no padrão oficial da Receita Federal.
pub fn compare_receita_rows(a: &DocsFiscais, b: &DocsFiscais) -> Ordering {
    chave_ordenacao(a).cmp(&chave_ordenacao(b))
}

/// Ordena em paralelo com [`compare_receita_rows`].
pub fn sort_receita_rows(rows: &mut [DocsFiscais]) {
    rows.par_sort_by(compare_receita_rows);
}

// Transformação: CT-e.

pub fn convert_cte_to_receita(cte: &InfoCte, options: impl Into<ReceitaOptions>) -> DocsFiscais {
    let options = options.into();
    let (contribuinte_cnpj, contribuinte_nome, participante_cnpj, participante_nome) =
        cte_contrib_and_part(cte);
    let (remetente_doc, remetente_nome) =
        doc_e_nome(&cte.remetente_cnpj, &cte.remetente_cpf, &cte.remetente_nome);
    let (destinatario_cnpj, destinatario_nome) = doc_e_nome(
        &cte.destinatario_cnpj,
        &cte.destinatario_cpf,
        &cte.destinatario_nome,
    );

    let papel = cte.tomador_codigo.as_ref().map(|codigo| {
        match codigo {
            CodigoTomador::Remetente => "Remetente",
            CodigoTomador::Expedidor => "Expedidor",
            CodigoTomador::Recebedor => "Recebedor",
            CodigoTomador::Destinatario => "Destinatário",
            CodigoTomador::Outros => "Outros",
        }
        .to_string()
    });
    let outro_tomador = match cte.tomador_codigo {
        Some(CodigoTomador::Outros) => primeiro_texto([&cte.tomador_cnpj, &cte.tomador_cpf]),
        _ => None,
    };

    let cfop = cte.cfop.map(|c| c.to_string()).unwrap_or_default();
    let valor_total = moeda(cte.valor_total);
    let entrada_saida = if cfop.is_empty() {
        String::new()
    } else {
        entrada_ou_saida(cfop_is_entrada(&cfop))
    };

    DocsFiscais {
        contribuinte_cnpj,
        contribuinte_nome,
        entrada_ou_saida: entrada_saida,
        participante_cnpj,
        participante_nome,
        regime_tributario: cte.emitente_crt.map(u64::from),
        remetente_cnpj1: remetente_doc.clone(),
        remetente_cnpj2: remetente_doc,
        remetente_nome,
        remetente_municipio: texto_opt(cte.remetente_ender_municipio.as_deref()),
        tomador_papel1: papel.clone(),
        tomador_papel2: papel,
        tomador_cnpj1: outro_tomador.clone(),
        tomador_cnpj2: outro_tomador,
        inicio_estado: texto_opt(cte.uf_inicio.as_deref()),
        inicio_municipio: texto_opt(cte.mun_inicio.as_deref()),
        termino_estado: texto_opt(cte.uf_termino.as_deref()),
        termino_municipio: texto_opt(cte.mun_termino.as_deref()),
        destinatario_cnpj,
        destinatario_nome,
        local_entrega: texto_opt(cte.local_entrega_nome.as_deref()),
        descricao_natureza: texto_opt(cte.nat_operacao.as_deref()),
        cancelada: format_cancelada(cte.cancelado.as_deref()),
        origem: cte.doc_tipo.clone(),
        modelo: match cte.doc_tipo.as_str() {
            "GTVe" => "Guia de Transporte de Valores Eletrônica GTV-e",
            "CTeSimp" => "Conhecimento de Transporte Eletrônico Simplificado CT-e",
            "CTeOS" => "Conhecimento de Transporte Eletrônico para Outros Serviços CT-e OS",
            _ => "Conhecimento de Transporte Eletrônico CT-e",
        }
        .to_string(),
        num_doc: cte.numero_da_nota.map(u64::from),
        chave: texto_opt(cte.cte.as_deref()),
        chave_de_acesso: format_cte_linked_keys(cte, options.diversos),
        observacoes_gerais: texto_opt(cte.obs_gerais.as_deref()),
        dia_emissao: cte.data_emissao.map(DataEmissao::from),
        numero_item: Some(1),
        cfop: cte.cfop.map(|c| Valor::Unico(u64::from(c))),
        descricao_cfop: nao_vazio(lookup_cfop_desc(&cfop)),
        aliq_cofins: aliquota(cte.aliq_cofins),
        aliq_pis: aliquota(cte.aliq_pis),
        valor_total,
        valor_item: valor_total,
        valor_cofins: moeda(cte.v_cofins),
        valor_pis: moeda(cte.v_pis),
        valor_ipi: moeda(cte.v_ipi),
        valor_bc_iss: moeda(cte.v_bc_iss),
        valor_iss: moeda(cte.v_iss),
        aliq_icms: aliquota(cte.aliq_icms.map(|a| a / 100.0)),
        valor_bc_icms: moeda(cte.v_bc_icms),
        valor_icms: moeda(cte.v_icms),
        valor_icms_sub: moeda(cte.v_icms_st),
        ..Default::default()
    }
}

fn chaves_unicas<'a>(chaves: impl IntoIterator<Item = &'a String>) -> BTreeSet<String> {
    chaves
        .into_iter()
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .collect()
}

fn juntar_chaves(mut chaves: BTreeSet<String>, propria: Option<&str>) -> Option<String> {
    if let Some(propria) = propria {
        chaves.remove(propria.trim());
    }
    (!chaves.is_empty()).then(|| chaves.into_iter().collect::<Vec<_>>().join(", "))
}

fn format_cte_linked_keys(cte: &InfoCte, diversos: bool) -> Option<String> {
    let correlatas = cte.get_correlated_nfes();
    let mut chaves = chaves_unicas(correlatas.iter().chain(&cte.nfes));

    if diversos {
        return match chaves.len() {
            0 | 1 => chaves.pop_first(),
            _ => Some(DIVERSOS.to_string()),
        };
    }

    chaves.extend(chaves_unicas(&cte.get_correlated_ctes()));
    juntar_chaves(chaves, cte.cte.as_deref())
}

fn format_nfe_linked_keys(nfe: &InfoNfe, diversos: bool) -> Option<String> {
    if diversos {
        return None;
    }
    let chaves = chaves_unicas(nfe.ctes.iter().chain(&nfe.nfes_relacionadas));
    juntar_chaves(chaves, nfe.nfe.as_deref())
}

// Transformação: NF-e (Item 0 + Itens 1..N).

/// Valor base do item segundo det/vItem ou a composição VB01-10/W16-10.
pub fn nfe_item_vb01_base(item: &InfoNfe) -> f64 {
    item.v_item_total.unwrap_or_else(|| {
        item.v_prod
            .map(|v_prod| {
                (v_prod - item.v_desc.unwrap_or(0.0)
                    + item.v_frete.unwrap_or(0.0)
                    + item.v_seg.unwrap_or(0.0)
                    + item.v_outro.unwrap_or(0.0)
                    + item.v_ipi.unwrap_or(0.0)
                    + item.v_icms_st.unwrap_or(0.0))
                .max(0.0)
            })
            .unwrap_or(0.0)
    })
}

/// Valor proporcional de cada item de uma NF-e, na prioridade oficial.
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
                    const TOLERANCIA_RATEIO_NFE: f64 = 0.02;
                    if crate::dentro_tolerancia(total_vb01, v_nf, TOLERANCIA_RATEIO_NFE) {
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

/// Valor próprio do item declarado no XML (`det/vItem` ou `prod/vProd`).
/// Sem ambos, a célula fica vazia no layout multi-item (Mandamento 02).
pub fn nfe_item_tem_valor(item: &InfoNfe) -> bool {
    item.v_item_total.is_some() || item.v_prod.is_some()
}

pub fn convert_nfe_chunk_to_receita(
    chunk: &[InfoNfe],
    options: impl Into<ReceitaOptions>,
) -> Vec<DocsFiscais> {
    let Some(first) = chunk.first() else {
        return Vec::new();
    };

    let opt_entrada = match first.tp_nf.as_deref().map(str::trim) {
        Some("0") => Some(true),
        Some("1") => Some(false),
        _ => first.cfop.map(|c| cfop_is_entrada(&c.to_string())),
    };
    let is_entrada = opt_entrada.unwrap_or(false);
    let (participante_cnpj, participante_nome) = doc_e_nome(
        &first.destinatario_cnpj,
        &first.destinatario_cpf,
        &first.destinatario_nome,
    );
    let (contribuinte_cnpj, contribuinte_nome) = doc_e_nome(
        &first.emitente_cnpj,
        &first.emitente_cpf,
        &first.emitente_nome,
    );

    // Colunas comuns a todas as linhas da nota.
    let base = DocsFiscais {
        contribuinte_cnpj,
        contribuinte_nome,
        entrada_ou_saida: opt_entrada.map_or_else(String::new, entrada_ou_saida),
        participante_cnpj,
        participante_nome,
        regime_tributario: first.emitente_crt.map(u64::from),
        observacoes: build_nfe_observacoes(
            first.info_adic_fisco.as_deref(),
            first.info_adic_contribuinte.as_deref(),
        ),
        descricao_natureza: texto_opt(first.nat_operacao.as_deref()),
        cancelada: format_cancelada(first.cancelado.as_deref()),
        origem: "NFe".to_string(),
        modelo: match first
            .modelo
            .as_deref()
            .and_then(crate::ModeloDoc::from_code)
        {
            Some(crate::ModeloDoc::Nfce65) => "Nota Fiscal de Consumidor Eletrônica",
            _ => "Nota Fiscal Eletrônica",
        }
        .to_string(),
        num_doc: first.numero_da_nota.map(u64::from),
        chave: texto_opt(first.nfe.as_deref()),
        chave_de_acesso: format_nfe_linked_keys(first, options.into().diversos),
        dia_emissao: first.data_emissao.map(DataEmissao::from),
        ..Default::default()
    };

    let multi_item = chunk.len() > 1;
    let totais = || chunk.iter().filter_map(|item| item.valor_total_nfe);
    let proporcionais = nfe_chunk_proportional_values(chunk);
    let total_nota = if multi_item {
        totais()
            .find(|&v| v > 0.0)
            .or_else(|| totais().next())
            .or_else(|| {
                chunk
                    .iter()
                    .zip(&proporcionais)
                    .filter(|(item, _)| nfe_item_tem_valor(item))
                    .map(|(_, &v)| v)
                    .reduce(|a, b| a + b)
            })
    } else {
        None
    };

    let mut rows: Vec<DocsFiscais> = chunk
        .iter()
        .zip(&proporcionais)
        .zip(1..)
        .map(|((item, &proporcional), ordem)| {
            let tem = nfe_item_tem_valor(item) || (!multi_item && item.valor_total_nfe.is_some());
            let valor_item = moeda(tem.then_some(proporcional));
            DocsFiscais {
                numero_item: Some(item.n_item.map_or(ordem, |n| n as u64)),
                valor_total: if multi_item {
                    total_nota.map(|_| 0.0)
                } else {
                    valor_item
                },
                valor_item,
                ..linha_item(&base, item, is_entrada)
            }
        })
        .collect();

    if multi_item {
        let resumo = linha_resumo(base, &rows, moeda(total_nota));
        rows.insert(0, resumo);
    }

    rows
}

/// Colunas fiscais de um item (numeração e valor da nota são definidos pelo chamador).
fn linha_item(base: &DocsFiscais, item: &InfoNfe, is_entrada: bool) -> DocsFiscais {
    let cfop = item.cfop.map(|c| c.to_string()).unwrap_or_default();
    let cst_cofins = item.cst_cofins.map(|c| c.to_string()).unwrap_or_default();
    let cst_pis = item.cst_pis.map(|c| c.to_string()).unwrap_or_default();
    let ncm = item
        .ncm
        .as_deref()
        .map(|s| s.remove_non_digits())
        .filter(|s| !s.is_empty());

    DocsFiscais {
        natureza_bc: lookup_natureza_bc_desc(&cfop, &cst_pis)
            .or_else(|| lookup_natureza_bc_desc(&cfop, &cst_cofins))
            .and_then(nao_vazio),
        numero_di: item.n_di.map(Valor::Unico),
        cfop: item.cfop.map(|c| Valor::Unico(u64::from(c))),
        descricao_cfop: nao_vazio(lookup_cfop_desc(&cfop)),
        descricao_mercadoria: texto_opt(item.descricao.as_deref()),
        descricao_ncm: ncm
            .as_deref()
            .and_then(|ncm| nao_vazio(lookup_ncm_desc(ncm))),
        ncm,
        aliq_cofins: aliquota(item.aliq_cofins),
        aliq_pis: aliquota(item.aliq_pis),
        cst_descricao_cofins: nao_vazio(lookup_cst_pis_cofins_desc(&cst_cofins, is_entrada)),
        cst_descricao_pis: nao_vazio(lookup_cst_pis_cofins_desc(&cst_pis, is_entrada)),
        valor_desconto: moeda(item.v_desc),
        valor_seguro: moeda(item.v_seg),
        valor_cofins: moeda(item.v_cofins),
        valor_pis: moeda(item.v_pis),
        valor_ipi: moeda(item.v_ipi),
        valor_bc_iss: moeda(item.v_bc_iss),
        valor_iss: moeda(item.v_iss),
        aliq_icms: aliquota(item.aliq_icms.map(|a| a / 100.0)),
        valor_bc_icms: moeda(item.v_bc_icms),
        valor_icms: moeda(item.v_icms),
        valor_icms_sub: moeda(item.v_icms_st),
        ..base.clone()
    }
}

/// Linha sintética `Item 0`: consolida os itens; valores por item ficam vazios.
fn linha_resumo(base: DocsFiscais, itens: &[DocsFiscais], valor_total: Option<f64>) -> DocsFiscais {
    let texto = |campo: fn(&DocsFiscais) -> &Option<String>| {
        colapsar(itens.iter().map(|r| campo(r).clone()), DIVERSOS.to_string())
    };
    let ncm = texto(|r| &r.ncm);
    let descricao_ncm = if ncm.as_deref() == Some(DIVERSOS) {
        ncm.clone()
    } else {
        texto(|r| &r.descricao_ncm)
    };

    DocsFiscais {
        natureza_bc: texto(|r| &r.natureza_bc),
        numero_di: colapsar(itens.iter().map(|r| r.numero_di), Valor::Diversos),
        numero_item: Some(0),
        cfop: colapsar(itens.iter().map(|r| r.cfop), Valor::Diversos),
        descricao_cfop: texto(|r| &r.descricao_cfop),
        descricao_mercadoria: texto(|r| &r.descricao_mercadoria),
        ncm,
        descricao_ncm,
        aliq_cofins: colapsar(itens.iter().map(|r| r.aliq_cofins), Valor::Diversos),
        aliq_pis: colapsar(itens.iter().map(|r| r.aliq_pis), Valor::Diversos),
        cst_descricao_cofins: texto(|r| &r.cst_descricao_cofins),
        cst_descricao_pis: texto(|r| &r.cst_descricao_pis),
        valor_total,
        valor_item: valor_total.map(|_| 0.0),
        ..base
    }
}

fn build_nfe_observacoes(fisco: Option<&str>, contribuinte: Option<&str>) -> Option<String> {
    let partes: Vec<String> = [
        ("Informações do fisco", fisco),
        ("Informações do contribuinte", contribuinte),
    ]
    .into_iter()
    .filter_map(|(rotulo, valor)| texto_opt(valor).map(|v| format!("{rotulo}: {v}")))
    .collect();

    (!partes.is_empty()).then(|| partes.join(" "))
}

// Funções auxiliares.

fn nao_vazio(texto: &str) -> Option<String> {
    let trimmed = texto.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Texto do XML sem quebras de linha; vazio é ausente (`None`).
fn texto_opt(texto: Option<&str>) -> Option<String> {
    texto
        .map(crate::strip_line_breaks)
        .filter(|s| !s.trim().is_empty())
}

fn primeiro_texto(candidatos: [&Option<String>; 2]) -> Option<String> {
    candidatos.into_iter().find_map(|c| texto_opt(c.as_deref()))
}

fn doc_e_nome(
    cnpj: &Option<String>,
    cpf: &Option<String>,
    nome: &Option<String>,
) -> (Option<String>, Option<String>) {
    (primeiro_texto([cnpj, cpf]), texto_opt(nome.as_deref()))
}

/// Valor comum a todos os itens (inclusive ausência) ou `diversos`.
fn colapsar<T: PartialEq>(mut valores: impl Iterator<Item = Option<T>>, diversos: T) -> Option<T> {
    let primeiro = valores.next()?;
    if valores.all(|v| v == primeiro) {
        primeiro
    } else {
        Some(diversos)
    }
}

/// Arredonda (metade para longe de zero); não finito é ausente.
fn arredondar(valor: Option<f64>, casas: i32) -> Option<f64> {
    let fator = 10_f64.powi(casas);
    valor
        .filter(|v| v.is_finite())
        .map(|v| (v * fator).round() / fator)
        .map(|r| if r == 0.0 { 0.0 } else { r })
}

/// Valor monetário com 2 casas.
fn moeda(valor: Option<f64>) -> Option<f64> {
    arredondar(valor, 2)
}

/// Alíquota com 4 casas.
fn aliquota(valor: Option<f64>) -> Option<Valor<f64>> {
    arredondar(valor, 4).map(Valor::Unico)
}

fn entrada_ou_saida(is_entrada: bool) -> String {
    if is_entrada { "Entrada" } else { "Saída" }.to_string()
}

fn format_cancelada(cancelado: Option<&str>) -> String {
    if cancelado.is_some_and(|s| s.trim().eq_ignore_ascii_case("Sim")) {
        "Sim".to_string()
    } else {
        "Não".to_string()
    }
}

fn cfop_is_entrada(cfop: &str) -> bool {
    cfop.trim().starts_with(['1', '2', '3'])
}

#[cfg(test)]
mod tests_receita {
    use super::*;

    const DIV_F64: Option<Valor<f64>> = Some(Valor::Diversos);

    fn unico<T>(valor: T) -> Option<Valor<T>> {
        Some(Valor::Unico(valor))
    }

    fn data(ano: i32, mes: u32, dia: u32) -> Option<DataEmissao> {
        NaiveDate::from_ymd_opt(ano, mes, dia).map(DataEmissao::from)
    }

    fn para_csv(row: &DocsFiscais) -> String {
        let mut wtr = csv::WriterBuilder::new()
            .delimiter(b';')
            .from_writer(Vec::new());
        wtr.serialize(row).unwrap();
        String::from_utf8(wtr.into_inner().unwrap()).unwrap()
    }

    fn linha_exemplo() -> DocsFiscais {
        DocsFiscais {
            contribuinte_nome: Some("TRANSPORTADORA MODELO LOGISTICA LTDA".to_string()),
            chave: Some("00123".to_string()),
            regime_tributario: Some(3),
            dia_emissao: data(2024, 1, 31),
            numero_di: Some(Valor::Diversos),
            cfop: unico(5932),
            aliq_cofins: DIV_F64,
            aliq_icms: unico(0.2),
            valor_total: Some(211.04),
            valor_desconto: Some(0.0),
            ..Default::default()
        }
    }

    #[test]
    fn test_headers_56_e_limites() {
        let h = DocsFiscais::get_headers();
        assert_eq!(h.len(), 56);
        assert_eq!(h[0], "CNPJ do Contribuinte : NF Item (Todos)");
        assert_eq!(h[28], "Chave da Nota Fiscal Eletrônica : NF Item (Todos)");
        assert_eq!(
            h[55],
            "ICMS por Substituição: Valor do Tributo : NF Item (Todos) SOMA"
        );
    }

    #[test]
    fn test_csv_ausente_vazio_e_roundtrip() {
        let csv = para_csv(&linha_exemplo());
        assert!(csv.contains(";31/01/2024;*DIVERSOS*;"));
        assert!(!csv.contains("None") && !csv.contains("<N/D>"));

        let mut rdr = csv::ReaderBuilder::new()
            .delimiter(b';')
            .from_reader(csv.as_bytes());
        let lida: DocsFiscais = rdr.deserialize().next().unwrap().unwrap();
        assert_eq!(lida, linha_exemplo());
    }

    #[test]
    fn test_spill_roundtrip_postcard() {
        for row in [DocsFiscais::default(), linha_exemplo()] {
            let bytes = postcard::to_stdvec(&row).unwrap();
            let lida: DocsFiscais = postcard::from_bytes(&bytes).unwrap();
            assert_eq!(lida, row);
        }
    }

    #[test]
    fn test_para_excel_preserva_a_data() {
        let row = linha_exemplo();
        let excel = row.clone().para_excel();
        assert_eq!(
            excel.dia_emissao.map(|d| d.data),
            row.dia_emissao.map(|d| d.data)
        );
        assert_ne!(
            serde_json::to_string(&excel.dia_emissao).unwrap(),
            serde_json::to_string(&row.dia_emissao).unwrap()
        );
    }

    #[test]
    fn test_colapsar() {
        let colapso = |v: &[Option<u8>]| colapsar(v.iter().copied(), 0);
        assert_eq!(colapso(&[Some(5), Some(5)]), Some(5));
        assert_eq!(colapso(&[Some(5), Some(6)]), Some(0));
        assert_eq!(colapso(&[Some(5), None]), Some(0));
        assert_eq!(colapso(&[None, None]), None);
        assert_eq!(colapso(&[]), None);
    }

    #[test]
    fn test_ausente_diferente_de_zero_real() {
        assert_eq!(moeda(None), None);
        assert_eq!(moeda(Some(f64::NAN)), None);
        assert_eq!(moeda(Some(0.0)), Some(0.0));
        assert_eq!(moeda(Some(100.00000000000001)), Some(100.0));
        assert_eq!(aliquota(None), None);
        assert_eq!(aliquota(Some(0.0)), unico(0.0));
    }

    #[test]
    fn test_ordenacao_ausente_numeros_diversos() {
        let com = |crt: Option<u64>, num_doc: u64| DocsFiscais {
            regime_tributario: crt,
            num_doc: Some(num_doc),
            ..Default::default()
        };
        let mut rows = [com(Some(3), 10), com(Some(3), 9), com(None, 10)];
        sort_receita_rows(&mut rows);
        assert_eq!(rows, [com(None, 10), com(Some(3), 9), com(Some(3), 10)]);
        assert!(None < unico(u64::MAX) && unico(u64::MAX) < Some(Valor::Diversos));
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
        assert_eq!(r.regime_tributario, Some(3));
        assert_eq!(r.num_doc, Some(241884));
        assert_eq!(r.numero_item, Some(1));
        assert_eq!(r.cfop, unico(5932));
        assert_eq!(r.numero_di, None);
        assert_eq!(r.valor_bc_icms, Some(211.04));
        assert_eq!(r.aliq_icms, unico(0.20));
        assert_eq!(r.valor_icms, Some(42.21));
        assert_eq!(r.valor_total, Some(211.04));
        assert_eq!(r.dia_emissao, data(2024, 1, 31));
        assert_eq!(r.ncm, None);
        assert_eq!(r.tomador_papel1, None);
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
        assert_eq!(r.remetente_cnpj2.as_deref(), Some("22.222.222/0002-91"));
        assert_eq!(r.remetente_nome.as_deref(), Some("REMETENTE MODELO SA"));
        assert_eq!(r.remetente_municipio.as_deref(), Some("MARACANAU"));
        assert_eq!(r.tomador_papel2.as_deref(), Some("Remetente"));
        assert_eq!(
            r.observacoes_gerais.as_deref(),
            Some("Complementar do CT-e")
        );
        assert_eq!(r.chave_de_acesso, None);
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
        assert_eq!(res[0].numero_item, Some(0));
        assert_eq!(res[0].valor_total, Some(412.34));
        assert_eq!(res[0].valor_item, Some(0.0));
        assert_eq!(res[0].cfop, Some(Valor::Diversos));
        assert_eq!(res[0].ncm.as_deref(), Some(DIVERSOS));
        assert_eq!(res[0].aliq_pis, DIV_F64);
        assert_eq!(res[0].aliq_cofins, DIV_F64);
        assert_eq!(res[0].valor_icms_sub, None);
        assert_eq!(res[1].numero_item, Some(1));
        assert_eq!(res[1].valor_item, Some(112.34));
        assert_eq!(res[1].valor_icms_sub, Some(12.34));
        assert_eq!(res[1].aliq_pis, unico(0.65));
        assert_eq!(res[1].aliq_cofins, unico(3.0));
        assert_eq!(res[1].ncm.as_deref(), Some("73269090"));
        assert_eq!(res[2].valor_item, Some(300.0));
    }

    #[test]
    fn test_diversos_vs_correlacoes() {
        let k1 = "35260122222222000291550010018611891935989130".to_string();
        let k2 = "35260122222222000291550010018611901935989131".to_string();
        let mut c = cte_base();
        c.nfes_vinculados = vec![k1.clone()];
        c.nfes = vec![k1.clone(), k2.clone()];
        assert_eq!(
            ctes_to_receita(std::slice::from_ref(&c), true)[0]
                .chave_de_acesso
                .as_deref(),
            Some(DIVERSOS)
        );
        assert_eq!(
            ctes_to_receita(&[c], false)[0].chave_de_acesso,
            Some(format!("{k1}, {k2}"))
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
        assert_eq!(rec[0].numero_item, Some(0));
        assert_eq!(rec[1].valor_item, Some(98.0));
        assert_eq!(rec[1].valor_icms, None);
        assert_eq!(rec[2].valor_item, Some(38.0));
        assert_eq!(rec[3].valor_item, Some(40.0));
    }

    #[test]
    fn test_regressao_cte_icms_outra_uf_7pct_nome_historico() {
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
        assert_eq!(r.valor_bc_icms, Some(115.35));
        assert_eq!(r.aliq_icms, unico(0.07));
        assert_eq!(r.valor_icms, Some(8.07));
        assert_eq!(
            r.contribuinte_nome.as_deref(),
            Some("TRANSPORTADORA EXEMPLO NORTE LTDA")
        );
        assert_eq!(r.remetente_municipio.as_deref(), Some("INDAIATUBA"));
        assert_eq!(r.inicio_municipio.as_deref(), Some("Indaiatuba"));
        assert_eq!(r.chave_de_acesso, None);
    }

    #[test]
    fn test_sanitizacao_texto_vazio_vira_none() {
        let mut r = DocsFiscais {
            observacoes_gerais: Some("Linha 1\r\nLinha  2\tFim".to_string()),
            observacoes: Some(String::new()),
            regime_tributario: Some(3),
            ..Default::default()
        };
        r.sanitize(false, false);
        assert_eq!(
            r.observacoes_gerais.as_deref(),
            Some("Linha 1 Linha  2 Fim")
        );
        assert_eq!(r.observacoes, None);
        r.sanitize(true, true);
        assert_eq!(r.observacoes_gerais.as_deref(), Some("Linha 1 Linha 2 Fim"));
        assert_eq!(r.regime_tributario, Some(3));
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
        assert_eq!(rows[0].numero_item, Some(0));
        assert_eq!(rows[0].valor_total, Some(155.0));
        assert_eq!(rows[1].valor_item, Some(103.25));
        assert_eq!(rows[2].valor_item, Some(51.75));
    }

    #[test]
    fn test_mandamento_02_ausente_nao_inventa_zero_nem_entrada_saida() {
        let cte_vazio = InfoCte {
            cte: Some("35260111111111000191570010000000011000000011".to_string()),
            ..Default::default()
        };
        let row_cte = &ctes_to_receita(&[cte_vazio], false)[0];
        assert_eq!(row_cte.valor_total, None);
        assert_eq!(row_cte.valor_item, None);
        assert_eq!(row_cte.entrada_ou_saida, "");

        let nfe_vazia = vec![
            InfoNfe {
                nfe: Some("35260111111111000191550010000000021000000022".to_string()),
                n_item: Some(1),
                ..Default::default()
            },
            InfoNfe {
                nfe: Some("35260111111111000191550010000000021000000022".to_string()),
                n_item: Some(2),
                ..Default::default()
            },
        ];
        let rows_nfe = nfes_to_receita(&nfe_vazia, false);
        assert_eq!(rows_nfe.len(), 3);
        for row in &rows_nfe {
            assert_eq!(row.valor_total, None);
            assert_eq!(row.valor_item, None);
            assert_eq!(row.entrada_ou_saida, "");
        }
    }
}
