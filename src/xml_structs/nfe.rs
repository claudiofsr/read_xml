//! # Processamento de XML de NF-e
//!
//! Este módulo gerencia o mapeamento, a desserialização e a estruturação de dados
//! extraídos de documentos fiscais eletrônicos correspondentes à Nota Fiscal Eletrônica (NF-e).
//!
//! Fornece suporte robusto e retrocompatível para todas as versões ativas no Brasil,
//! tirando proveito de wrappers `Option<T>` e do atributo `default` para neutralizar
//! variações de leiaute e desordenações de tags no fluxo de leitura.
//!
//! Módulo gerado originalmente a partir de múltiplos esquemas XML (arquivos `.xsd`)
//! utilizando ferramentas como Apache XMLBeans (`xsd2inst`) para geração de instâncias
//! e o utilitário `read_xml` com a opção `-s` para conversão em estruturas Rust de desserialização.
//!
//! Para gerar esquemas a partir do XSD original (requer Apache XMLBeans):
//!
//! ```console
//! xsd2inst procNFe_v4.00.xsd -name nfeProc -dl > procNFe_v4.00.xml
//! xsd2inst nfe_v4.00.xsd -name NFe -dl > nfe_v4.00.xml
//! xsd2inst procNFe_v4.00.xsd -name ProcInutNFe procInutNFe_v4.00.xsd -dl > procInutNFe_v4.00.xml
//! ```
//!
//! E para converter as instâncias XML em estruturas Rust equivalentes:
//!
//! ```console
//! read-xml -s procNFe_v4.00.xml > procNFe_v4.00.rs
//! read-xml -s nfe_v4.00.xml > nfe_v4.00.rs
//! read-xml -s procInutNFe_v4.00.xml > procInutNFe_v4.00.rs
//! ```
//!
//! Maiores detalhes sobre os esquemas podem ser obtidos nos portais oficiais da SEFAZ:
//! * <https://dfe-portal.svrs.rs.gov.br/Nfe>
//! * <https://dfe-portal.svrs.rs.gov.br/NFE/ConsultaSchema>

use chrono::NaiveDate;
use claudiofsr_lib::UniqueElements;
use rust_xlsxwriter::serialize_option_datetime_to_excel;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use struct_iterable::Iterable;

use crate::{
    Arguments, GetID, GetKey, InfoExtension, Information, KeysExtension, OptExt, StructExtension,
    serialize_vec_string,
    xml_structs::{
        agente::{Agente, AgenteExtension},
        assinaturas::Signature,
        aut_xml::{AutXML, InfRespTec},
        cobranca::Cobranca,
        entrega::Entrega,
        impostos::Total,
        integrated_dev_env::Ide,
        nfe_detalhamento::*,
        pagamento::Pagamento,
    },
};

/// Representação intermediária e consolidada de uma Nota Fiscal Eletrônica (NF-e).
///
/// Esta estrutura unifica dados do emitente, destinatário, valores de tributos e itens
/// individuais para facilitar a exportação subsequente para planilhas (XLSX) ou arquivos CSV.
#[derive(Debug, Default, Serialize, Deserialize, Clone, Iterable)]
pub struct InfoNfe {
    /// Versão do leiaute XML correspondente.
    #[serde(rename = "Versão XML", default)]
    pub versao: Option<String>,

    /// CNPJ do Emitente formatado.
    #[serde(rename = "CNPJ do Emitente", default)]
    pub emitente_cnpj: Option<String>,

    /// CPF do Emitente formatado.
    #[serde(rename = "CPF do Emitente", default)]
    pub emitente_cpf: Option<String>,

    /// Código do Regime Tributário (CRT) do Emitente.
    #[serde(rename = "CRT (Código do Regime Tributário) do Emitente", default)]
    pub emitente_crt: Option<u8>,

    /// Nome ou Razão Social do Emitente.
    #[serde(rename = "Nome ou Razão Social do Emitente", default)]
    pub emitente_nome: Option<String>,

    /// Nome Fantasia do Emitente.
    #[serde(rename = "Nome Fantasia do Emitente", default)]
    pub emitente_fantasia: Option<String>,

    /// Município do endereço do Emitente.
    #[serde(rename = "Municípo do Emitente", default)]
    pub emitente_ender_municipio: Option<String>,

    /// Sigla do Estado (UF) do Emitente.
    #[serde(rename = "Estado do Emitente", default)]
    pub emitente_ender_estado: Option<String>,

    /// CNPJ do Destinatário formatado.
    #[serde(rename = "CNPJ do Destinatário", default)]
    pub destinatario_cnpj: Option<String>,

    /// CPF do Destinatário formatado.
    #[serde(rename = "CPF do Destinatário", default)]
    pub destinatario_cpf: Option<String>,

    /// Nome ou Razão Social do Destinatário.
    #[serde(rename = "Nome ou Razão Social do Destinatário", default)]
    pub destinatario_nome: Option<String>,

    /// Município do endereço do Destinatário.
    #[serde(rename = "Municípo do Destinatário", default)]
    pub destinatario_ender_municipio: Option<String>,

    /// Sigla do Estado (UF) do Destinatário.
    #[serde(rename = "Estado do Destinatário", default)]
    pub destinatario_ender_estado: Option<String>,

    /// Chave de acesso única do documento fiscal contendo 44 dígitos.
    #[serde(rename = "Chave do Documento Fiscal", default)]
    pub nfe: Option<String>,

    /// Registro indicador da origem do documento (p. ex., "NFe").
    #[serde(rename = "Registro de Origem")]
    pub doc_tipo: String,

    /// Indicador se o documento fiscal correspondente foi cancelado.
    #[serde(rename = "Cancelado", default)]
    pub cancelado: Option<String>,

    /// Modelo do documento fiscal (`55` = NF-e, `65` = NFC-e).
    #[serde(rename = "Modelo", default)]
    pub modelo: Option<String>,

    /// Tipo da Operação (`0` = Entrada, `1` = Saída).
    #[serde(rename = "Tipo da Operação (Entrada/Saída)", default)]
    pub tp_nf: Option<String>,

    /// Natureza da Operação (`<natOp>`).
    #[serde(rename = "Natureza da Operação", default)]
    pub nat_operacao: Option<String>,

    /// Número sequencial da Nota Fiscal.
    #[serde(rename = "Nº do Documento Fiscal", default)]
    pub numero_da_nota: Option<u32>,

    /// Data de emissão da Nota Fiscal.
    #[serde(
        rename = "Data de Emissão",
        serialize_with = "serialize_option_datetime_to_excel",
        default
    )]
    pub data_emissao: Option<NaiveDate>,

    /// Data em que ocorreu a saída ou a entrega da mercadoria.
    #[serde(
        rename = "Data de Saída / Entrega",
        serialize_with = "serialize_option_datetime_to_excel",
        default
    )]
    pub data_saida: Option<NaiveDate>,

    /// Número do item dentro da Nota Fiscal.
    #[serde(rename = "Nº do Item", default)]
    pub n_item: Option<u32>,

    /// Quantidade de itens totais contidos na Nota Fiscal.
    #[serde(rename = "Nº de Itens")]
    pub numero_de_itens: usize,

    /// Número do Documento de Importação (DI/DSI/DA) se aplicável.
    #[serde(rename = "Nº do Documento de Importação", default)]
    pub n_di: Option<u64>,

    /// Descrição detalhada do produto ou serviço correspondente ao item.
    #[serde(rename = "Descrição", default)]
    pub descricao: Option<String>,

    /// Código Fiscal de Operações e Prestações (CFOP) do item.
    #[serde(rename = "CFOP (Código Fiscal de Operações e Prestações)", default)]
    pub cfop: Option<u16>,

    /// Código da Nomenclatura Comum do Mercosul (NCM).
    #[serde(rename = "NCM (Nomenclatura Comum do Mercosul)", default)]
    pub ncm: Option<String>,

    /// Informações adicionais de interesse do Contribuinte.
    #[serde(
        rename = "Informações complementares de interesse do Contribuinte",
        default
    )]
    pub info_adic_contribuinte: Option<String>,

    /// Informações adicionais de interesse do Fisco.
    #[serde(rename = "Informações adicionais de interesse do Fisco", default)]
    pub info_adic_fisco: Option<String>,

    /// Código de Situação Tributária (CST) do PIS.
    #[serde(rename = "CST de PIS/PASEP", default)]
    pub cst_pis: Option<u8>,

    /// Código de Situação Tributária (CST) do COFINS.
    #[serde(rename = "CST de COFINS", default)]
    pub cst_cofins: Option<u8>,

    /// Chaves de CT-e relacionados a este documento fiscal.
    #[serde(
        rename = "Informações de CTes relacionados",
        serialize_with = "serialize_vec_string",
        default
    )]
    pub ctes: Vec<String>,

    /// Chaves de NF-e referenciadas/relacionadas a este documento fiscal.
    #[serde(
        rename = "Informações de NFes relacionados",
        serialize_with = "serialize_vec_string",
        default
    )]
    pub nfes_relacionadas: Vec<String>,

    /// Chaves de NF-es (modelo 55) relacionadas.
    #[serde(
        rename = "NF-es Correlacionadas (Modelo 55)",
        serialize_with = "serialize_vec_string",
        default
    )]
    pub nfes_55: Vec<String>,

    /// Chaves de NFC-es (modelo 65) relacionadas.
    #[serde(
        rename = "NFC-es Correlacionadas (Modelo 65)",
        serialize_with = "serialize_vec_string",
        default
    )]
    pub nfces_65: Vec<String>,

    /// Chaves de CT-es (modelo 57) relacionados.
    #[serde(
        rename = "CT-es Correlacionados (Modelo 57)",
        serialize_with = "serialize_vec_string",
        default
    )]
    pub ctes_57: Vec<String>,

    /// Chaves de GTV-es (modelo 64) relacionadas.
    #[serde(
        rename = "GTV-es Correlacionadas (Modelo 64)",
        serialize_with = "serialize_vec_string",
        default
    )]
    pub gtves_64: Vec<String>,

    /// Chaves de CT-es OS (modelo 67) relacionados.
    #[serde(
        rename = "CT-es OS Correlacionados (Modelo 67)",
        serialize_with = "serialize_vec_string",
        default
    )]
    pub ctes_os_67: Vec<String>,

    /// Referências estratificadas por código de modelo (`01..=99`, sem misturar categorias).
    #[serde(
        rename = "Referências Estratificadas por Modelo",
        serialize_with = "crate::serialize_model_map",
        default
    )]
    pub referencias_por_modelo: BTreeMap<crate::ModeloDoc, BTreeSet<String>>,

    /// Detalhes de tomadores vinculados aos CT-es relacionados.
    #[serde(
        rename = "(CNPJ_CPF e Atributo) dos Tomadores dos CTes com Valores e Porcentagens decrescentes",
        serialize_with = "serialize_vec_string",
        default
    )]
    pub tomadores: Vec<String>,

    /// Valor consolidado dos fretes de CT-es correlacionados.
    #[serde(rename = "Valor Total de CTes", default)]
    pub valor_total_ctes: Option<f64>,

    /// Valor Total da Nota Fiscal Eletrônica (vNF).
    #[serde(rename = "Valor Total da NFe", default)]
    pub valor_total_nfe: Option<f64>,

    /// Valor somado correspondente a todos os produtos listados na NF-e.
    #[serde(rename = "Valor Total dos Itens", default)]
    pub valor_total_itens: Option<f64>,

    /// Valor do produto correspondente a este item específico (vProd).
    #[serde(rename = "Valor do Item", default)]
    pub v_prod: Option<f64>,

    /// Valor de desconto aplicado sobre o item.
    #[serde(rename = "Valor do Desconto", default)]
    pub v_desc: Option<f64>,

    /// Valor de frete imputado a este item fiscal.
    #[serde(rename = "Valor do Frete", default)]
    pub v_frete: Option<f64>,

    /// Valor de seguro imputado a este item fiscal.
    #[serde(rename = "Valor do Seguro", default)]
    pub v_seg: Option<f64>,

    /// Alíquota correspondente ao imposto PIS.
    #[serde(rename = "Alíquota de PIS/PASEP", default)]
    pub aliq_pis: Option<f64>,

    /// Alíquota correspondente ao imposto COFINS.
    #[serde(rename = "Alíquota de COFINS", default)]
    pub aliq_cofins: Option<f64>,

    /// Valor monetário calculado correspondente ao PIS do item.
    #[serde(rename = "Valor de PIS/PASEP", default)]
    pub v_pis: Option<f64>,

    /// Valor monetário calculado correspondente ao COFINS do item.
    #[serde(rename = "Valor de COFINS", default)]
    pub v_cofins: Option<f64>,

    /// Valor monetário calculado correspondente ao IPI do item.
    #[serde(rename = "Valor de IPI", default)]
    pub v_ipi: Option<f64>,

    /// Base de cálculo monetária do ISS do item.
    #[serde(rename = "Valor da Base de Cálculo do ISS", default)]
    pub v_bc_iss: Option<f64>,

    /// Valor monetário calculado correspondente ao ISS do item.
    #[serde(rename = "Valor de ISS", default)]
    pub v_iss: Option<f64>,

    /// Base de cálculo monetária adotada para apuração do ICMS do item.
    #[serde(rename = "Valor da Base de Cálculo do ICMS", default)]
    pub v_bc_icms: Option<f64>,

    /// Alíquota percentual do ICMS correspondente.
    #[serde(rename = "Alíquota de ICMS", default)]
    pub aliq_icms: Option<f64>,

    /// Valor calculado correspondente ao ICMS debitado para o item.
    #[serde(rename = "Valor de ICMS", default)]
    pub v_icms: Option<f64>,

    /// Valor calculado correspondente ao ICMS-ST do item.
    #[serde(rename = "Valor de ICMS ST", default)]
    pub v_icms_st: Option<f64>,

    /// Outras despesas acessórias imputadas ao item (`vOutro`).
    #[serde(rename = "Valor de Outras Despesas", default)]
    pub v_outro: Option<f64>,

    /// Valor total do item conforme `<det><vItem>` ou composição VB01-10/W16-10.
    #[serde(rename = "Valor Total do Item (VB01-10)", default)]
    pub v_item_total: Option<f64>,
}

impl crate::SanitizeText for InfoNfe {
    fn sanitize(&mut self, collapse_spaces: bool, clean_escapes: bool) {
        self.doc_tipo.sanitize(collapse_spaces, clean_escapes);
        for campo in [
            &mut self.versao,
            &mut self.emitente_cnpj,
            &mut self.emitente_cpf,
            &mut self.emitente_nome,
            &mut self.emitente_fantasia,
            &mut self.emitente_ender_municipio,
            &mut self.emitente_ender_estado,
            &mut self.destinatario_cnpj,
            &mut self.destinatario_cpf,
            &mut self.destinatario_nome,
            &mut self.destinatario_ender_municipio,
            &mut self.destinatario_ender_estado,
            &mut self.nfe,
            &mut self.cancelado,
            &mut self.modelo,
            &mut self.tp_nf,
            &mut self.nat_operacao,
            &mut self.descricao,
            &mut self.ncm,
            &mut self.info_adic_contribuinte,
            &mut self.info_adic_fisco,
        ] {
            campo.sanitize(collapse_spaces, clean_escapes);
            campo.take_if(|s| s.is_empty());
        }
        for lista in [
            &mut self.ctes,
            &mut self.nfes_relacionadas,
            &mut self.nfes_55,
            &mut self.nfces_65,
            &mut self.ctes_57,
            &mut self.gtves_64,
            &mut self.ctes_os_67,
            &mut self.tomadores,
        ] {
            lista.sanitize(collapse_spaces, clean_escapes);
        }
    }
}

impl InfoNfe {
    /// Retorna a chave de acesso da NF-e caso esteja presente.
    pub fn get_chave(&self) -> Option<String> {
        self.nfe.clone()
    }

    /// Determina se o documento é válido (chave presente e sem marcação de cancelamento).
    pub fn is_valid(&self) -> bool {
        self.nfe.is_some() && self.cancelado.is_none()
    }

    /// Determina se o documento foi cancelado.
    pub fn is_canceled(&self) -> bool {
        self.nfe.is_some() && self.cancelado.is_some()
    }

    /// Remove duplicatas e ordena os vetores de chaves correlacionadas.
    pub fn get_unique_elements(&mut self) {
        for vec in [
            &mut self.ctes,
            &mut self.nfes_relacionadas,
            &mut self.nfes_55,
            &mut self.nfces_65,
            &mut self.ctes_57,
            &mut self.gtves_64,
            &mut self.ctes_os_67,
        ] {
            if vec.len() > 1 {
                vec.unique_ordered();
            }
        }
    }

    /// Consolida as chaves de NF-es correlacionadas (estrito modelo 55).
    pub fn get_correlated_nfes(&self) -> Vec<String> {
        crate::filter_keys_by_model(&self.nfes_relacionadas, crate::ModeloDoc::Nfe55)
    }

    /// Consolida as chaves de NFC-es correlacionadas (estrito modelo 65).
    pub fn get_correlated_nfces(&self) -> Vec<String> {
        crate::filter_keys_by_model(&self.nfes_relacionadas, crate::ModeloDoc::Nfce65)
    }

    /// Consolida as chaves de CT-es correlacionados (estrito modelo 57).
    pub fn get_correlated_ctes(&self) -> Vec<String> {
        crate::filter_keys_by_model(&self.ctes, crate::ModeloDoc::Cte57)
    }

    /// Consolida as chaves de GTV-es correlacionadas (estrito modelo 64).
    pub fn get_correlated_gtves(&self) -> Vec<String> {
        crate::filter_keys_by_model(&self.ctes, crate::ModeloDoc::Gtve64)
    }

    /// Consolida as chaves de CT-es OS correlacionados (estrito modelo 67).
    pub fn get_correlated_ctes_os(&self) -> Vec<String> {
        crate::filter_keys_by_model(&self.ctes, crate::ModeloDoc::CteOs67)
    }

    /// Retorna apenas referências de documentos do mesmo modelo (55 ou 65).
    pub fn get_same_model_nfe_refs(&self) -> Vec<String> {
        match self.nfe.as_deref().and_then(crate::ModeloDoc::from_chave) {
            Some(crate::ModeloDoc::Nfe55) => self.get_correlated_nfes(),
            Some(crate::ModeloDoc::Nfce65) => self.get_correlated_nfces(),
            _ => Vec::new(),
        }
    }

    /// Atualiza as coleções estratificadas por modelo (`55`, `65`, `57`, `64`, `67`)
    /// e consolida todos os demais modelos (`01..=99`) em `referencias_por_modelo`.
    pub fn sync_model_collections(&mut self) {
        self.nfes_55 = self.get_correlated_nfes();
        self.nfces_65 = self.get_correlated_nfces();
        self.ctes_57 = self.get_correlated_ctes();
        self.gtves_64 = crate::filter_keys_by_model(
            self.ctes.iter().chain(&self.gtves_64),
            crate::ModeloDoc::Gtve64,
        );
        self.ctes_os_67 = crate::filter_keys_by_model(
            self.ctes.iter().chain(&self.ctes_os_67),
            crate::ModeloDoc::CteOs67,
        );

        for chave in self
            .ctes
            .iter()
            .chain(&self.nfes_relacionadas)
            .chain(&self.gtves_64)
            .chain(&self.ctes_os_67)
        {
            crate::insert_chave_in_model_map(&mut self.referencias_por_modelo, chave);
        }
    }

    /// Mescla chaves de CT-es (modelo 57) correlacionados preservando ordenação e unicidade.
    pub fn merge_ctes<'a, I: IntoIterator<Item = &'a String>>(&mut self, ctes: I) {
        let mut merged: BTreeSet<String> = self.ctes.iter().cloned().collect();
        merged.extend(ctes.into_iter().cloned());
        self.ctes = merged.into_iter().collect();
        self.sync_model_collections();
    }

    /// Mescla chaves de documentos relacionados preservando ordenação e unicidade.
    pub fn merge_related_nfes<'a, I: IntoIterator<Item = &'a String>>(&mut self, nfes: I) {
        let mut merged: BTreeSet<String> = self.nfes_relacionadas.iter().cloned().collect();
        merged.extend(nfes.into_iter().cloned());
        self.nfes_relacionadas = merged.into_iter().collect();
        self.sync_model_collections();
    }
}

impl KeysExtension for [InfoNfe] {
    /// Extrai e consolida todas as chaves de acesso únicas de uma coleção de notas fiscais.
    fn get_chaves(&self) -> BTreeSet<String> {
        self.iter().flat_map(|info| info.get_chave()).collect()
    }
}

impl InfoExtension for InfoNfe {}

impl GetKey for InfoNfe {
    /// Implementação auxiliar para agregação segura em hash maps de dados cruzados.
    fn get_chave(&self) -> Option<String> {
        self.nfe.clone()
    }
}

impl GetID<Option<(String, u32)>> for InfoNfe {
    /// Gera um identificador único composto pela combinação da chave de acesso e do número do item fiscal.
    fn get_id(&self) -> Option<(String, u32)> {
        if let (Some(nfe), Some(n_item)) = (&self.nfe, self.n_item) {
            Some((nfe.clone(), n_item))
        } else {
            None
        }
    }
}

/// Representa a extração primária dos dados consolidados de um item da NF-e.
#[derive(Debug, Default, Serialize, Deserialize, Clone)]
pub struct Item {
    /// Número sequencial do item.
    n_item: Option<u32>,
    /// Documento de Importação vinculado.
    n_di: Option<u64>,
    /// Nome descritivo do produto.
    x_prod: Option<String>,
    /// CFOP aplicável à transação deste item.
    cfop: Option<u16>,
    /// NCM do produto.
    ncm: Option<String>,
    /// CST correspondente ao imposto PIS.
    cst_pis: Option<u8>,
    /// CST correspondente ao imposto COFINS.
    cst_cofins: Option<u8>,
    /// Valor monetário bruto do produto.
    v_prod: Option<f64>,
    /// Desconto proporcional concedido ao item.
    v_desc: Option<f64>,
    /// Valor proporcional do frete.
    v_frete: Option<f64>,
    /// Valor proporcional do seguro.
    v_seg: Option<f64>,
    /// Alíquota do imposto PIS.
    aliq_pis: Option<f64>,
    /// Alíquota do imposto COFINS.
    aliq_cofins: Option<f64>,
    /// Valor acumulado apurado para o PIS.
    v_pis: Option<f64>,
    /// Valor acumulado apurado para o COFINS.
    v_cofins: Option<f64>,
    /// Valor acumulado apurado para o IPI.
    v_ipi: Option<f64>,
    /// Base de cálculo do ISS.
    v_bc_iss: Option<f64>,
    /// Valor acumulado apurado para o ISS.
    v_iss: Option<f64>,
    /// Base de cálculo apurada para o ICMS.
    v_bc_icms: Option<f64>,
    /// Alíquota adotada para o ICMS.
    aliq_icms: Option<f64>,
    /// Valor de ICMS correspondente.
    v_icms: Option<f64>,
    /// Valor de ICMS-ST correspondente.
    v_icms_st: Option<f64>,
    /// Outras despesas acessórias (`vOutro`).
    v_outro: Option<f64>,
    /// Valor total do item (`det/vItem` ou VB01-10).
    v_item_total: Option<f64>,
}

/// Estrutura correspondente ao protocolo de recepção e processamento de NF-e (`<nfeProc>`).
#[derive(Debug, Serialize, Deserialize)]
pub struct NfeProc {
    /// Versão do layout da distribuição.
    #[serde(rename = "@versao", default)]
    pub versao: Option<String>,
    /// Namespace XML correspondente ao protocolo.
    #[serde(rename = "@xmlns:nfe", default)]
    pub xmlns_nfe: Option<String>,
    /// Namespace XML correspondente às assinaturas digitais.
    #[serde(rename = "@xmlns:xd", default)]
    pub xmlns_xd: Option<String>,
    /// Texto bruto contido no nó se aplicável.
    #[serde(rename = "$text", default)]
    pub text: Option<String>,
    /// Estrutura contendo o documento fiscal eletrônico principal.
    #[serde(rename = "NFe")]
    pub nfe: Nfe,
    /// Protocolo de autorização de uso do documento fiscal.
    #[serde(rename = "protNFe")]
    pub prot_nfe: ProtNfe,
}

impl StructExtension for NfeProc {
    /// Converte os nós desserializados deste protocolo de NF-e para informações consolidadas.
    fn get_information(&self, xml_path: &std::path::Path, arguments: &Arguments) -> Information {
        if arguments.verbose {
            println!("nfe xml_path: {xml_path:?}");
            println!("nfe_proc: {self:#?}\n");
        }
        Information::Nfe(self.get_infos())
    }
}

impl NfeProc {
    /// Retorna a versão declarada no nó inicial do protocolo de NF-e.
    pub fn get_versao(&self) -> Option<String> {
        self.versao.get_not_empty()
    }

    /// Extrai a chave de acesso da NF-e a partir dos metadados do protocolo ou atributo `@Id`.
    pub fn get_nfe(&self) -> Option<String> {
        self.prot_nfe
            .inf_prot
            .ch_nfe
            .get_key()
            .or_else(|| self.nfe.get_chave_from_id())
    }

    /// Retorna uma coleção de estruturas `InfoNfe` unificadas a partir dos itens do XML da NF-e.
    pub fn get_infos(&self) -> Vec<InfoNfe> {
        let versao = self.get_versao().or_else(|| {
            self.nfe
                .inf_nfe
                .as_ref()
                .and_then(|inf| inf.versao.get_not_empty())
        });
        let mut infos = self.nfe.get_infos(self.get_nfe(), versao);
        if self
            .prot_nfe
            .inf_prot
            .c_stat
            .as_deref()
            .is_some_and(|s| matches!(s.trim(), "101" | "151" | "155"))
        {
            for info in &mut infos {
                info.cancelado = Some("Sim".to_string());
            }
        }
        infos
    }
}

/// Representação estrutural direta da tag `<NFe>` correspondente ao documento.
#[derive(Debug, Serialize, Deserialize)]
pub struct Nfe {
    /// Atributo do namespace XML do documento.
    #[serde(rename = "@xmlns", default)]
    pub xmlns: Option<String>,
    /// Bloco de informações detalhadas da NF-e.
    #[serde(rename = "infNFe", default)]
    pub inf_nfe: Option<InfNfe>,
    /// Informações suplementares da NF-e (p. ex. QR Code).
    #[serde(rename = "infNFeSupl", default)]
    pub inf_nfe_supl: Option<InfNfeSupl>,
    /// Bloco contendo a assinatura digital da NF-e (opcional para XMLs em digitação).
    #[serde(rename = "Signature", default)]
    pub signature: Option<Signature>,
}

impl StructExtension for Nfe {
    fn get_information(&self, xml_path: &std::path::Path, arguments: &Arguments) -> Information {
        if arguments.verbose {
            println!("nfe xml_path: {xml_path:?}");
            println!("nfe: {self:#?}\n");
        }
        let versao = self
            .inf_nfe
            .as_ref()
            .and_then(|inf| inf.versao.get_not_empty());
        Information::Nfe(self.get_infos(self.get_chave_from_id(), versao))
    }
}

impl Nfe {
    /// Extrai a chave de acesso de 44 dígitos do atributo `@Id` de `<infNFe>`.
    pub fn get_chave_from_id(&self) -> Option<String> {
        crate::extract_chave_from_id(self.inf_nfe.as_ref()?.id.as_deref(), "NFe")
    }

    /// Obtém as informações complementares destinadas ao contribuinte.
    pub fn get_info_adic_cpl(&self) -> Option<String> {
        self.inf_nfe
            .as_ref()
            .and_then(InfNfe::get_info_adic_contribuinte)
    }

    /// Obtém as informações adicionais de interesse do fisco.
    pub fn get_info_adic_fisco(&self) -> Option<String> {
        self.inf_nfe.as_ref().and_then(InfNfe::get_info_adic_fisco)
    }

    /// Mapeia sequencialmente os produtos associados aos itens fiscais de `<NFe>`.
    pub fn get_itens(&self) -> Vec<Item> {
        let Some(info) = self.inf_nfe.as_ref() else {
            return Vec::new();
        };

        info.det
            .iter()
            .map(|item| {
                let produto = &item.prod;
                let imposto = &item.imposto;
                let v_outro = produto.get_v_outro();
                let v_icms_st = imposto.get_v_icms_st();
                let v_ipi = imposto.get_v_ipi();
                let is_fat_direto_veic = produto
                    .veic_prod
                    .as_ref()
                    .and_then(|v| v.tp_op.as_deref())
                    .is_some_and(|s| s.trim() == "2");
                let compoe_total = produto.ind_tot.as_deref().is_none_or(|s| s.trim() != "0");
                let v_item_calc = produto.v_prod.map(|v_prod| {
                    let v_prod_efetivo = if compoe_total { v_prod } else { 0.0 };
                    let st_parcela = if is_fat_direto_veic {
                        0.0
                    } else {
                        v_icms_st.unwrap_or(0.0) + imposto.get_v_fcpst().unwrap_or(0.0)
                    };
                    v_prod_efetivo
                        - produto.v_desc.unwrap_or(0.0)
                        - imposto.get_v_icms_deson_dedutivel().unwrap_or(0.0)
                        + st_parcela
                        + produto.v_frete.unwrap_or(0.0)
                        + produto.v_seg.unwrap_or(0.0)
                        + v_outro.unwrap_or(0.0)
                        + imposto.get_v_ii().unwrap_or(0.0)
                        + v_ipi.unwrap_or(0.0)
                        + item.get_v_ipi_devol().unwrap_or(0.0)
                        + imposto.get_v_pis_st_somado().unwrap_or(0.0)
                        + imposto.get_v_cofins_st_somado().unwrap_or(0.0)
                });
                let v_item_total = item
                    .get_valor_liquido_item()
                    .or(v_item_calc)
                    .map(|v| (v * 100.0).round() / 100.0);

                Item {
                    n_item: item.n_item.trim().parse().ok(),
                    n_di: produto.get_num_dec_importacao(),
                    x_prod: produto.get_descricao(),
                    cfop: produto.get_cfop(),
                    ncm: produto.get_ncm(),
                    cst_pis: imposto.get_cst_pis(),
                    cst_cofins: imposto.get_cst_cofins(),
                    v_prod: produto.v_prod,
                    v_desc: produto.v_desc,
                    v_frete: produto.v_frete,
                    v_seg: produto.v_seg,
                    aliq_pis: imposto.get_aliq_pis(),
                    aliq_cofins: imposto.get_aliq_cofins(),
                    v_pis: imposto.get_v_pis(),
                    v_cofins: imposto.get_v_cofins(),
                    v_ipi,
                    v_bc_iss: imposto.get_v_bc_iss(),
                    v_iss: imposto.get_v_iss(),
                    v_bc_icms: imposto.get_v_bc_icms(),
                    aliq_icms: imposto.get_aliq_icms(),
                    v_icms: imposto.get_v_icms(),
                    v_icms_st,
                    v_outro,
                    v_item_total,
                }
            })
            .collect()
    }

    /// Monta a coleção de estruturas `InfoNfe` a partir de `<NFe>`, chave e versão opcionais.
    pub fn get_infos(&self, nfe: Option<String>, versao: Option<String>) -> Vec<InfoNfe> {
        let itens = self.get_itens();
        let numero_de_itens = itens.len();
        let valor_total_itens = itens
            .iter()
            .filter_map(|item| item.v_prod)
            .reduce(|acc, val| acc + val);

        let inf_nfe = self.inf_nfe.as_ref();
        let emitente_cnpj = inf_nfe.and_then(InfNfe::get_emit_cnpj);
        let emitente_cpf = inf_nfe.and_then(InfNfe::get_emit_cpf);
        let emitente_crt = inf_nfe.and_then(InfNfe::get_cod_reg_trib);
        let emitente_nome = inf_nfe.and_then(InfNfe::get_emit_nome);
        let emitente_fantasia = inf_nfe.and_then(InfNfe::get_emit_fantasia);
        let emitente_ender_municipio = inf_nfe.and_then(InfNfe::get_emit_ender_municipio);
        let emitente_ender_estado = inf_nfe.and_then(InfNfe::get_emit_ender_estado);
        let destinatario_cnpj = inf_nfe.and_then(InfNfe::get_dest_cnpj);
        let destinatario_cpf = inf_nfe.and_then(InfNfe::get_dest_cpf);
        let destinatario_nome = inf_nfe.and_then(InfNfe::get_dest_nome);
        let destinatario_ender_municipio = inf_nfe.and_then(InfNfe::get_dest_ender_municipio);
        let destinatario_ender_estado = inf_nfe.and_then(InfNfe::get_dest_ender_estado);
        let modelo = inf_nfe.and_then(|inf| inf.ide.modelo.get_not_empty());
        let tp_nf = inf_nfe.and_then(|inf| inf.ide.tp_nf.get_not_empty());
        let nat_operacao = inf_nfe.and_then(|inf| inf.ide.nat_operacao.get_not_empty());
        let numero_da_nota = inf_nfe.and_then(|inf| inf.ide.get_num_nfe());
        let data_emissao = inf_nfe.and_then(|inf| inf.ide.get_dt_emissao());
        let data_saida = inf_nfe.and_then(|inf| inf.ide.get_dt_saida());
        let info_adic_contribuinte = self.get_info_adic_cpl();
        let info_adic_fisco = self.get_info_adic_fisco();
        let valor_total_nfe = inf_nfe.and_then(|inf| inf.total.get_valor_nfe());

        let mut extra_por_modelo: BTreeMap<crate::ModeloDoc, BTreeSet<String>> = BTreeMap::new();
        let (mut nfes_relacionadas, mut ctes_diretos) = inf_nfe
            .map(|inf| inf.ide.get_correlated_refs())
            .unwrap_or_default();
        fn push_dfe_ref(
            dfe: &DFeReferenciado,
            extra_por_modelo: &mut BTreeMap<crate::ModeloDoc, BTreeSet<String>>,
            nfes_relacionadas: &mut Vec<String>,
            ctes_diretos: &mut Vec<String>,
        ) {
            if let Some(k) = dfe.chave_acesso.get_key() {
                crate::insert_chave_in_model_map(extra_por_modelo, &k);
                match crate::ModeloDoc::from_chave(&k) {
                    Some(
                        crate::ModeloDoc::Cte57
                        | crate::ModeloDoc::Gtve64
                        | crate::ModeloDoc::CteOs67,
                    ) => ctes_diretos.push(k),
                    Some(crate::ModeloDoc::Nfe55 | crate::ModeloDoc::Nfce65) => {
                        nfes_relacionadas.push(k);
                    }
                    _ => {}
                }
            }
        }
        if let Some(inf) = inf_nfe {
            if let Some(dfe) = &inf.dfe_referenciado {
                push_dfe_ref(
                    dfe,
                    &mut extra_por_modelo,
                    &mut nfes_relacionadas,
                    &mut ctes_diretos,
                );
            }
            if let Some(gov) = &inf.ide.g_compra_gov
                && let Some(refs) = &gov.ref_dfe_ant
            {
                for raw in refs {
                    if let Some(k) = Some(raw.as_str()).get_key() {
                        crate::insert_chave_in_model_map(&mut extra_por_modelo, &k);
                    }
                }
            }
            for r in inf.ide.nfref.iter().flatten() {
                if let Some(nf) = &r.ref_nf
                    && let Some(m) = nf.modelo.as_deref()
                {
                    let id = format!(
                        "{}/{}/{}/{}",
                        nf.c_uf.as_deref().unwrap_or("").trim(),
                        nf.aamm.as_deref().unwrap_or("").trim(),
                        nf.serie.as_deref().unwrap_or("").trim(),
                        nf.n_nf.as_deref().unwrap_or("").trim()
                    );
                    crate::insert_doc_in_model_map(&mut extra_por_modelo, m, id);
                }
                if let Some(nfp) = &r.ref_nfp
                    && let Some(m) = nfp.modelo.as_deref()
                {
                    let id = format!(
                        "{}/{}/{}/{}",
                        nfp.c_uf.as_deref().unwrap_or("").trim(),
                        nfp.aamm.as_deref().unwrap_or("").trim(),
                        nfp.serie.as_deref().unwrap_or("").trim(),
                        nfp.n_nf.as_deref().unwrap_or("").trim()
                    );
                    crate::insert_doc_in_model_map(&mut extra_por_modelo, m, id);
                }
                if let Some(ecf) = &r.ref_ecf
                    && let Some(m) = ecf.modelo.as_deref()
                {
                    let id = format!(
                        "{}/{}",
                        ecf.n_ecf.as_deref().unwrap_or("").trim(),
                        ecf.n_coo.as_deref().unwrap_or("").trim()
                    );
                    crate::insert_doc_in_model_map(&mut extra_por_modelo, m, id);
                }
            }
            if let Some(pv) = &inf.g_pgto_vinc
                && let Some(pgtos) = &pv.g_pgto
            {
                for p in pgtos {
                    if let Some(mj) = &p.g_multa_juros
                        && let Some(k) = mj.ch_cte_ref.get_key()
                    {
                        crate::insert_chave_in_model_map(&mut extra_por_modelo, &k);
                        ctes_diretos.push(k);
                    }
                }
            }
            for det in &inf.det {
                if let Some(dfe) = &det.dfe_referenciado {
                    push_dfe_ref(
                        dfe,
                        &mut extra_por_modelo,
                        &mut nfes_relacionadas,
                        &mut ctes_diretos,
                    );
                }
                if let Some(exports) = &det.prod.det_export {
                    for exp in exports {
                        if let Some(ind) = &exp.export_ind
                            && let Some(k) = ind.ch_nfe.get_key()
                        {
                            crate::insert_chave_in_model_map(&mut extra_por_modelo, &k);
                            nfes_relacionadas.push(k);
                        }
                    }
                }
            }
        }
        for k in nfes_relacionadas.iter().chain(&ctes_diretos) {
            crate::insert_chave_in_model_map(&mut extra_por_modelo, k);
        }
        nfes_relacionadas.unique_ordered();
        ctes_diretos.unique_ordered();

        itens
            .into_iter()
            .map(|item| InfoNfe {
                versao: versao.clone(),
                emitente_cnpj: emitente_cnpj.clone(),
                emitente_cpf: emitente_cpf.clone(),
                emitente_crt,
                emitente_nome: emitente_nome.clone(),
                emitente_fantasia: emitente_fantasia.clone(),
                emitente_ender_municipio: emitente_ender_municipio.clone(),
                emitente_ender_estado: emitente_ender_estado.clone(),
                destinatario_cnpj: destinatario_cnpj.clone(),
                destinatario_cpf: destinatario_cpf.clone(),
                destinatario_nome: destinatario_nome.clone(),
                destinatario_ender_municipio: destinatario_ender_municipio.clone(),
                destinatario_ender_estado: destinatario_ender_estado.clone(),
                nfe: nfe.clone(),
                doc_tipo: "NFe".to_string(),
                cancelado: None,
                modelo: modelo.clone(),
                tp_nf: tp_nf.clone(),
                nat_operacao: nat_operacao.clone(),
                numero_da_nota,
                data_emissao,
                data_saida,
                n_item: item.n_item,
                numero_de_itens,
                n_di: item.n_di,
                descricao: item.x_prod,
                cfop: item.cfop,
                ncm: item.ncm,
                info_adic_contribuinte: info_adic_contribuinte.clone(),
                info_adic_fisco: info_adic_fisco.clone(),
                cst_pis: item.cst_pis,
                cst_cofins: item.cst_cofins,
                ctes: ctes_diretos.clone(),
                nfes_relacionadas: nfes_relacionadas.clone(),
                nfes_55: Vec::new(),
                nfces_65: Vec::new(),
                ctes_57: Vec::new(),
                gtves_64: Vec::new(),
                ctes_os_67: Vec::new(),
                referencias_por_modelo: extra_por_modelo.clone(),
                tomadores: Vec::new(),
                valor_total_ctes: None,
                valor_total_nfe,
                valor_total_itens,
                v_prod: item.v_prod,
                v_desc: item.v_desc,
                v_frete: item.v_frete,
                v_seg: item.v_seg,
                aliq_pis: item.aliq_pis,
                aliq_cofins: item.aliq_cofins,
                v_pis: item.v_pis,
                v_cofins: item.v_cofins,
                v_ipi: item.v_ipi,
                v_bc_iss: item.v_bc_iss,
                v_iss: item.v_iss,
                v_bc_icms: item.v_bc_icms,
                aliq_icms: item.aliq_icms,
                v_icms: item.v_icms,
                v_icms_st: item.v_icms_st,
                v_outro: item.v_outro,
                v_item_total: item.v_item_total,
            })
            .map(|mut info| {
                info.sync_model_collections();
                info
            })
            .collect()
    }
}

/// Bloco de Informações da Nota Fiscal Eletrônica (`<infNFe>`).
///
/// ### Organização de Zoneamento Estrutural
///
/// Para suportar flexibilidade total a ordenações variante de tags vindas de múltiplos
/// emissores, esta estrutura adota o seguinte zoneamento de desserialização posicional do Serde:
///
/// 1. **Atributos XML no Topo (`@`)**: Capturados prioritariamente no início do parse,
///    mapeados para campos `Option<T>` com `default`.
/// 2. **Campos Opcionais no Centro (`#[serde(default)]`)**: Todos os blocos opcionais que
///    podem omitir sua presença no XML estão centralizados aqui e parametrizados de forma robusta.
/// 3. **Campos Estritamente Obrigatórios na Base**: Todos os nós declarados como indispensáveis
///    pela especificação nacional da SEFAZ para consistência física do documento (`ide`, `det`, `total`, `transp`).
#[derive(Debug, Serialize, Deserialize)]
pub struct InfNfe {
    // =========================================================================
    // 1. ATRIBUTOS DO NÓ XML (Sempre mapeados no topo com fallback default)
    // =========================================================================
    #[serde(rename = "@Id", default)]
    pub id: Option<String>,
    #[serde(rename = "@versao", default)]
    pub versao: Option<String>,

    // =========================================================================
    // 2. CAMPOS OPCIONAIS (Tolerantes a ausência ou inversão física de tags)
    // =========================================================================
    /// Emitente da NF-e.
    #[serde(rename = "emit", default)]
    pub emitente: Option<Agente>,

    /// Destinatário da NF-e.
    #[serde(rename = "dest", default)]
    pub destinatario: Option<Agente>,

    /// Lista de pessoas autorizadas a acessar o arquivo XML.
    #[serde(rename = "autXML", default)]
    pub aut_xml: Option<Vec<AutXML>>,

    /// Informações de Nota Fiscal emitida por órgão avulso.
    #[serde(rename = "avulsa", default)]
    pub avulsa: Option<Avulsa>,

    /// Informações do local de retirada física da mercadoria.
    #[serde(rename = "retirada", default)]
    pub retirada: Option<Retirada>,

    /// Informações do local de entrega física da mercadoria.
    #[serde(rename = "entrega", default)]
    pub entrega: Option<Entrega>,

    /// Dados de Cobrança (Faturas, duplicatas, etc.).
    #[serde(rename = "cobr", default)]
    pub cobr: Option<Cobranca>,

    /// Dados de Pagamento (Formas de pagamento, troco, etc.).
    #[serde(rename = "pag", default)]
    pub pag: Option<Pagamento>,

    /// Informações do intermediador de transação financeira.
    #[serde(rename = "infIntermed", default)]
    pub inf_intermed: Option<InfIntermed>,

    /// Bloco para inserção de informações adicionais (Fisco e Contribuinte).
    #[serde(rename = "infAdic", default)]
    pub inf_adic: Option<InfAdic>,

    /// Detalhes de exportação vinculados.
    #[serde(rename = "exporta", default)]
    pub exporta: Option<Exporta>,

    /// Detalhes de compra pública ou corporativa.
    #[serde(rename = "compra", default)]
    pub compra: Option<Compra>,

    /// Grupo de dados de cana-de-açúcar para produtores rurais.
    #[serde(rename = "cana", default)]
    pub cana: Option<Cana>,

    /// Detalhes cadastrais de responsabilidade técnica de software houses.
    #[serde(rename = "infRespTec", default)]
    pub inf_resp_tec: Option<InfRespTec>,

    /// Informações de produtos da agricultura, pecuária e produção florestal (`agropecuario` - NT 2024.003).
    #[serde(rename = "agropecuario", default)]
    pub agropecuario: Option<Agropecuario>,

    /// Documento Fiscal Eletrônico referenciado no cabeçalho da NF-e (`DFeReferenciado` - NT 2025.002 v1.53).
    #[serde(rename = "DFeReferenciado", default)]
    pub dfe_referenciado: Option<DFeReferenciado>,

    /// Vinculação com a transação de pagamento (`gPgtoVinc` - NT 2026.006).
    #[serde(rename = "gPgtoVinc", default)]
    pub g_pgto_vinc: Option<GPgtoVinc>,

    // =========================================================================
    // 3. CAMPOS ESTREITAMENTE OBRIGATÓRIOS (Sem default, posicionados na base)
    // =========================================================================
    /// Dados de identificação do documento fiscal eletrônico.
    #[serde(rename = "ide")]
    pub ide: Ide,

    /// Lista contendo os nós de detalhes de itens de mercadorias.
    #[serde(rename = "det")]
    pub det: Vec<Detalhes>,

    /// Totais consolidados de tributos, produtos e valores finais.
    #[serde(rename = "total")]
    pub total: Total,

    /// Detalhes sobre o transporte de cargas associado à nota.
    #[serde(rename = "transp")]
    pub transp: Transp,
}

/// Grupo de informações da Vinculação com a Transação de Pagamento (`<gPgtoVinc>` - NT 2026.006).
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GPgtoVinc {
    #[serde(rename = "gPgto", default)]
    pub g_pgto: Option<Vec<crate::xml_structs::cte::PgtoVincItem>>,
    #[serde(rename = "$text", default)]
    pub text: Option<String>,
}

/// Informações de produtos da agricultura, pecuária e produção florestal (`<agropecuario>` - NT 2024.003).
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Agropecuario {
    #[serde(rename = "defensivo", default)]
    pub defensivo: Option<Vec<Defensivo>>,
    #[serde(rename = "guiaTransito", default)]
    pub guia_transito: Option<GuiaTransito>,
}

/// Receituário agronômico para defensivos agrícolas (`<defensivo>`).
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Defensivo {
    #[serde(rename = "nReceituario", default)]
    pub n_receituario: Option<String>,
    #[serde(rename = "CPFRespTec", default)]
    pub cpf_resp_tec: Option<String>,
}

/// Guias de trânsito animal, vegetal ou florestal (`<guiaTransito>`).
#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct GuiaTransito {
    #[serde(rename = "tpGuia", default)]
    pub tp_guia: Option<String>,
    #[serde(rename = "UFGuia", default)]
    pub uf_guia: Option<String>,
    #[serde(rename = "serieGuia", default)]
    pub serie_guia: Option<String>,
    #[serde(rename = "nGuia", default)]
    pub n_guia: Option<String>,
}

impl InfNfe {
    /// Extrai o CNPJ cadastrado do Emitente.
    fn get_emit_cnpj(&self) -> Option<String> {
        self.emitente.get_ext_cnpj()
    }

    /// Extrai o CPF cadastrado do Emitente.
    fn get_emit_cpf(&self) -> Option<String> {
        self.emitente.get_ext_cpf()
    }

    /// Extrai a Razão Social cadastrada do Emitente.
    fn get_emit_nome(&self) -> Option<String> {
        self.emitente.get_ext_nome()
    }

    /// Extrai o Nome Fantasia cadastrado do Emitente.
    fn get_emit_fantasia(&self) -> Option<String> {
        self.emitente.get_ext_fantasia()
    }

    /// Extrai o Município cadastrado do Emitente.
    fn get_emit_ender_municipio(&self) -> Option<String> {
        self.emitente.get_ext_municipio()
    }

    /// Extrai o Estado correspondente ao endereço do Emitente.
    fn get_emit_ender_estado(&self) -> Option<String> {
        self.emitente.get_ext_estado()
    }

    /// Código do Regime Tributário.
    fn get_cod_reg_trib(&self) -> Option<u8> {
        self.emitente.get_ext_crt()
    }

    /// Extrai o CNPJ cadastrado do Destinatário.
    fn get_dest_cnpj(&self) -> Option<String> {
        self.destinatario.get_ext_cnpj()
    }

    /// Extrai o CPF cadastrado do Destinatário.
    fn get_dest_cpf(&self) -> Option<String> {
        self.destinatario.get_ext_cpf()
    }

    /// Extrai o Nome ou Razão Social do Destinatário.
    fn get_dest_nome(&self) -> Option<String> {
        self.destinatario.get_ext_nome()
    }

    /// Extrai o Município cadastrado do Destinatário.
    fn get_dest_ender_municipio(&self) -> Option<String> {
        self.destinatario.get_ext_municipio()
    }

    /// Extrai o Estado correspondente ao endereço do Destinatário.
    fn get_dest_ender_estado(&self) -> Option<String> {
        self.destinatario.get_ext_estado()
    }

    fn sanitize_info_adic(text: Option<&String>) -> Option<String> {
        text.and_then(|s| {
            let clean = crate::strip_line_breaks(s);
            (!clean.is_empty()).then_some(clean)
        })
    }

    /// Retorna as informações adicionais de interesse do contribuinte sem quebras de linha.
    fn get_info_adic_contribuinte(&self) -> Option<String> {
        self.inf_adic
            .as_ref()
            .and_then(|info| Self::sanitize_info_adic(info.inf_cpl.as_ref()))
    }

    /// Retorna as informações adicionais de interesse do fisco sem quebras de linha.
    fn get_info_adic_fisco(&self) -> Option<String> {
        self.inf_adic
            .as_ref()
            .and_then(|info| Self::sanitize_info_adic(info.inf_ad_fisco.as_ref()))
    }
}

#[cfg(test)]
mod test_functions {
    use super::*;
    use crate::XmlParserResult;
    use std::path::Path;

    // cargo test -- --help
    // cargo test -- --show-output
    // cargo test -- --show-output multiple_values

    #[test]
    /// `cargo test -- --show-output deserialize_xml_nfe_a`
    fn deserialize_xml_nfe_a() -> XmlParserResult<()> {
        let mut nfe_chaves = Vec::new();

        let xmls = [
            "35220412345678901234567890123456789012345678_NFe.xml",
            "35220956789012345678901234560030301250352046_NFe.xml",
        ];

        for xml in xmls {
            println!("xml: {xml}");
            let path = Path::new(xml);

            // Tenta desserializar o XML na estrutura NfeProc correspondente.
            let nfe_proc = NfeProc::xml_parse(path)?;

            if xml == xmls[0] {
                println!("nfe_proc: {nfe_proc:#?}");
            }

            let nfe = nfe_proc.get_nfe();
            println!("nfe: {nfe:?}");

            nfe_chaves.push(nfe);
        }

        let result = [
            Some("45678901234567890123456789012345678901234567".to_string()),
            Some("12345678901234567890123456789012345678901234".to_string()),
        ];

        assert_eq!(nfe_chaves, result);

        Ok(())
    }

    #[test]
    /// `cargo test -- --show-output deserialize_xml_nfe_b`
    fn deserialize_xml_nfe_b() -> XmlParserResult<()> {
        let mut nfe_chaves = Vec::new();

        let xmls = [
            "35250111111111000191550050003122171001027340_NFe.xml",
            "35250199999999999999550000000000021001034139_NFe.xml",
        ];

        // ---------------------------------------------------------------------
        // VALIDAÇÃO: Amostra XML 1 (Campos ausentes: 'dest', 'cobr'; Ordem: 'total' no topo)
        // ---------------------------------------------------------------------
        {
            let path_1 = Path::new(xmls[0]);
            let nfe_proc_1 = NfeProc::xml_parse(path_1)?;

            // Recupera a chave e adiciona ao vetor de controle
            let chave_1 = nfe_proc_1.get_nfe();
            nfe_chaves.push(chave_1);

            // Valida atributos mapeados no topo da InfNfe
            let inf_nfe_1 = nfe_proc_1.nfe.inf_nfe.as_ref().unwrap();
            assert_eq!(
                inf_nfe_1.id,
                Some("NFe12345678901234567890123456789012345678901234".to_string())
            );
            assert_eq!(inf_nfe_1.versao, Some("4.00".to_string()));

            // Valida se o bloco "emit" (opcional no meio) foi mapeado mesmo em ordem aleatória
            let emit_1 = inf_nfe_1.emitente.as_ref().unwrap();
            assert_eq!(emit_1.cnpj, Some("12345678901234".to_string()));
            assert_eq!(
                emit_1.x_nome,
                Some("BETA COMERCIO DE ALIMENTOS LTDA".to_string())
            );

            // Valida se "destinatario" (dest) e "cobranca" (cobr) foram resolvidos como None (ausentes)
            assert!(inf_nfe_1.destinatario.is_none());
            assert!(inf_nfe_1.cobr.is_none());

            // Valida campos obrigatórios (ide, det, total, transp)
            assert_eq!(inf_nfe_1.ide.num_cte, None); // Esta estrutura mapeia NF-e, não CT-e
            assert_eq!(inf_nfe_1.det.len(), 1);
            assert_eq!(inf_nfe_1.det[0].prod.c_prod, Some("ITEM123".to_string()));
            assert_eq!(inf_nfe_1.det[0].prod.v_prod, Some(1234.56));
            assert_eq!(
                inf_nfe_1.total.icmstot.as_ref().unwrap().v_nf,
                Some("123.45".to_string())
            );
            assert_eq!(inf_nfe_1.transp.mod_frete, Some("4".to_string()));

            // Valida bloco opcional "infAdic"
            let inf_adic_1 = inf_nfe_1.inf_adic.as_ref().unwrap();
            assert_eq!(
                inf_adic_1.inf_cpl,
                Some("INFORMACOES ADICIONAIS FICTICIAS - AGRADECEMOS A PARCERIA.".to_string())
            );
        }

        // ---------------------------------------------------------------------
        // VALIDAÇÃO: Amostra XML 2 (Campos ausentes: 'infAdic'; Ordem: 'pag' no topo)
        // ---------------------------------------------------------------------
        {
            let path_2 = Path::new(xmls[1]);
            let nfe_proc_2 = NfeProc::xml_parse(path_2)?;

            // Recupera a chave e adiciona ao vetor de controle
            let chave_2 = nfe_proc_2.get_nfe();
            nfe_chaves.push(chave_2);

            let inf_nfe_2 = nfe_proc_2.nfe.inf_nfe.as_ref().unwrap();
            assert_eq!(
                inf_nfe_2.id,
                Some("NFe12345678901234567890123456789012345678901234".to_string())
            );

            // Valida bloco "dest" presente neste XML
            let dest_2 = inf_nfe_2.destinatario.as_ref().unwrap();
            assert_eq!(dest_2.cnpj, Some("12345678901234".to_string()));
            assert_eq!(
                dest_2.x_nome,
                Some("COMERCIO DE ALIMENTOS FANTASIA LTDA".to_string())
            );

            // Valida bloco "cobr" presente neste XML
            let cobr_2 = inf_nfe_2.cobr.as_ref().unwrap();
            assert_eq!(
                cobr_2.fat.as_ref().unwrap().n_fat,
                Some("FAT-123".to_string())
            );
            assert_eq!(
                cobr_2.fat.as_ref().unwrap().v_orig,
                Some("1234.56".to_string())
            );

            // Valida que "infAdic" foi resolvido como None (ausente)
            assert!(inf_nfe_2.inf_adic.is_none());

            // Valida campos obrigatórios da base mapeados com sucesso
            assert_eq!(inf_nfe_2.det[0].prod.cfop, Some("1234".to_string())); // CFOP em IDE mapeado se presente, ou tratado
            assert_eq!(inf_nfe_2.det[0].prod.c_prod, Some("ITEM001".to_string()));
            assert_eq!(
                inf_nfe_2.total.icmstot.as_ref().unwrap().v_nf,
                Some("1234.56".to_string())
            );
        }

        // Validação final do comportamento das chaves extraídas
        let result = [
            Some("12345678901234567890123456789012345678901234".to_string()),
            Some("12345678901234567890123456789012345678904444".to_string()),
        ];

        assert_eq!(nfe_chaves, result);

        Ok(())
    }
}
