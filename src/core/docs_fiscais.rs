//! # Coleção Unificada de Documentos Fiscais
//!
//! Gerencia a consolidação global de notas fiscais, conhecimentos de transporte e e-Financeira.

use claudiofsr_lib::HashSetExtension;
use itertools::Itertools;
use rayon::prelude::*;
use std::{
    borrow::Borrow,
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs::File,
    io::Write,
    path::PathBuf,
};

use crate::{
    Arguments, CachedCompNfeSummary, CteComponents, Information, KeyDoc, SanitizeSliceExt,
    UniqueIdentification, XmlParserResult, get_ctes_grouped_by_payer,
    get_nfes_grouped_by_ncm_description, get_total_value_ctes, get_total_value_nfes,
    xml_structs::{
        cancelamento_cte::InfoCteCancel, cancelamento_nfe::InfoNfeCancel, cte::InfoCte,
        cte_evento::InfoCteEvento, efinanceira::InfoEFinanceira, nfe::InfoNfe,
        nfe_evento::InfoNfeEvento,
    },
};

pub trait KeysExtension {
    fn get_chaves(&self) -> BTreeSet<String>;
}

struct CteCorrelationBuckets<'a> {
    comps: &'a CteComponents,
    comp_nfes: &'a [HashSet<String>],
    solo_nfes: &'a HashMap<String, HashSet<String>>,
    comp_nfces: &'a [HashSet<String>],
    solo_nfces: &'a HashMap<String, HashSet<String>>,
}

/// Repositório de documentos fiscais eletrônicos apurados durante a execução.
#[derive(Debug, Default)]
pub struct ColecaoFiscal {
    pub ctes: Vec<InfoCte>,
    pub nfes: Vec<InfoNfe>,
    pub eventos_cte: Vec<InfoCteEvento>,
    pub eventos_nfe: Vec<InfoNfeEvento>,
    pub cancel_cte: Vec<InfoCteCancel>,
    pub cancel_nfe: Vec<InfoNfeCancel>,
    pub efinanceiras: Vec<InfoEFinanceira>,
}

impl ColecaoFiscal {
    pub fn new() -> Self {
        Self::default()
    }

    /// Retorna a quantidade de tipos distintos de documentos populados no lote.
    pub fn total(&self) -> usize {
        usize::from(!self.ctes.is_empty())
            + usize::from(!self.nfes.is_empty())
            + usize::from(!self.efinanceiras.is_empty())
    }

    /// Adiciona a variante de informação ao repositório correspondente.
    pub fn add_information(&mut self, info: Information) {
        match info {
            Information::Cte(c) => self.ctes.push(*c),
            Information::Nfe(n) => self.nfes.extend(n),
            Information::EventoCte(e) => self.eventos_cte.push(*e),
            Information::EventoNfe(e) => self.eventos_nfe.push(*e),
            Information::CancelamentoCte(c) => self.cancel_cte.push(*c),
            Information::CancelamentoNfe(c) => self.cancel_nfe.push(*c),
            Information::EFinanceira(ef) => self.efinanceiras.extend(ef),
            Information::None => (),
        }
    }

    /// Remove duplicatas em paralelo.
    pub fn unique(&mut self) {
        rayon::scope(|s| {
            s.spawn(|_| self.nfes = self.nfes.get_unique_id());
            s.spawn(|_| self.ctes = self.ctes.get_unique_id());
            s.spawn(|_| self.efinanceiras = self.efinanceiras.get_unique_id());
        });

        rayon::join(
            || {
                self.ctes
                    .par_iter_mut()
                    .for_each(|info| info.get_unique_elements());
            },
            || {
                self.nfes
                    .par_iter_mut()
                    .for_each(|info| info.get_unique_elements());
            },
        );
    }

    /// Ordena os documentos fiscais em paralelo com base em critérios contábeis estáveis.
    pub fn sort(&mut self) {
        rayon::scope(|s| {
            s.spawn(|_| self.nfes.par_sort_by(cmp_info_nfe));
            s.spawn(|_| self.ctes.par_sort_by(cmp_info_cte));
            s.spawn(|_| self.efinanceiras.par_sort_by(cmp_info_efin));
        });
    }

    /// Normaliza campos textuais em paralelo (`collapse_spaces`, `clean_escapes`).
    pub fn sanitize(&mut self, collapse_spaces: bool, clean_escapes: bool) {
        rayon::scope(|s| {
            s.spawn(|_| self.ctes.sanitize_par(collapse_spaces, clean_escapes));
            s.spawn(|_| self.nfes.sanitize_par(collapse_spaces, clean_escapes));
            s.spawn(|_| {
                self.efinanceiras
                    .sanitize_par(collapse_spaces, clean_escapes)
            });
        });
    }

    /// Libera da RAM os buffers de eventos e cancelamentos após a vinculação.
    pub fn clear_events(&mut self) {
        self.eventos_cte = Vec::new();
        self.eventos_nfe = Vec::new();
        self.cancel_cte = Vec::new();
        self.cancel_nfe = Vec::new();
    }

    /// Agrupa referências `&T` em paralelo sem clonar as structs de domínio.
    fn groupby_info_ref<T, F>(items: &[T], key_fn: F) -> BTreeMap<KeyDoc, Vec<&T>>
    where
        T: Sync,
        F: Fn(&T) -> Option<KeyDoc> + Sync,
    {
        items
            .par_iter()
            .filter_map(|info| key_fn(info).map(|key| (key, info)))
            .fold(
                BTreeMap::new,
                |mut acc: BTreeMap<KeyDoc, Vec<&T>>, (k, v)| {
                    acc.entry(k).or_default().push(v);
                    acc
                },
            )
            .reduce(BTreeMap::new, |mut acc, map| {
                for (k, v) in map {
                    acc.entry(k).or_default().extend(v);
                }
                acc
            })
    }

    /// Coleta chaves referenciadas pelos CT-es que não constam (nem válidas nem canceladas) no índice informado.
    fn get_chaves_nao_encontradas<V: Sync, I, F>(
        &self,
        docs_info: &BTreeMap<KeyDoc, V>,
        extractor: F,
    ) -> HashSet<String>
    where
        I: IntoIterator<Item = String>,
        F: Fn(&InfoCte) -> I + Sync,
    {
        self.ctes
            .par_iter()
            .filter(|info| info.is_valid())
            .flat_map(|info| {
                extractor(info)
                    .into_iter()
                    .filter(|chave| {
                        !docs_info.contains_key(&KeyDoc::new(chave, true))
                            && !docs_info.contains_key(&KeyDoc::new(chave, false))
                    })
                    .collect::<Vec<String>>()
            })
            .collect()
    }

    /// Mapeia cada CT-e válido para o conjunto de chaves correlacionadas válidas presentes em `docs_info`.
    fn groupby_cte_correlated_valid<V: Sync, I, F>(
        &self,
        docs_info: &BTreeMap<KeyDoc, V>,
        extractor: F,
    ) -> HashMap<String, HashSet<String>>
    where
        I: IntoIterator<Item = String>,
        F: Fn(&InfoCte) -> I + Sync,
    {
        self.ctes
            .par_iter()
            .filter(|info| info.is_valid())
            .filter_map(|info| {
                let cte_key = info.cte.as_ref()?;
                let validos: HashSet<String> = extractor(info)
                    .into_iter()
                    .filter(|doc| doc != cte_key && docs_info.contains_key(&KeyDoc::new(doc, true)))
                    .collect();
                (!validos.is_empty()).then_some((cte_key.clone(), validos))
            })
            .collect()
    }

    /// Obtain correlations between CTe and NFe (zero-clone reference indexing)
    ///
    /// CTe contém 1 item
    ///
    /// NFe contém vários itens
    pub fn get_correlations(&mut self, arguments: &Arguments) {
        let (
            comps,
            comp_nfes,
            solo_nfes,
            comp_nfces,
            solo_nfces,
            nfe_ctes,
            nfe_gtves_64,
            nfe_ctes_os_67,
            nfe_nfes,
        ) = {
            // 1. Indexação por referências separando válidos de cancelados
            let (cte_info, nfe_info) = rayon::join(
                || {
                    Self::groupby_info_ref(&self.ctes, |info| {
                        info.cte
                            .as_ref()
                            .map(|cte| KeyDoc::new(cte, info.is_valid()))
                    })
                },
                || {
                    Self::groupby_info_ref(&self.nfes, |info| {
                        info.nfe
                            .as_ref()
                            .map(|nfe| KeyDoc::new(nfe, info.is_valid()))
                    })
                },
            );

            // 2. Cruzamento estritamente estratificado por modelo (55, 65, 57, 64, 67)
            let mut ctes_nao_encontrados: HashSet<String> = HashSet::new();
            let mut nfes_nao_encontrados: HashSet<String> = HashSet::new();

            let mut cte_ctes: HashMap<String, HashSet<String>> = HashMap::new();
            let mut cte_nfes: HashMap<String, HashSet<String>> = HashMap::new();
            let mut cte_nfces: HashMap<String, HashSet<String>> = HashMap::new();

            rayon::scope(|s| {
                s.spawn(|_| {
                    ctes_nao_encontrados = self.get_chaves_nao_encontradas(&cte_info, |c| {
                        c.get_correlated_ctes()
                            .into_iter()
                            .chain(c.get_correlated_gtves())
                            .chain(c.get_correlated_ctes_os())
                            .collect::<Vec<_>>()
                    });
                });
                s.spawn(|_| {
                    nfes_nao_encontrados = self.get_chaves_nao_encontradas(&nfe_info, |c| {
                        c.get_correlated_nfes()
                            .into_iter()
                            .chain(c.get_correlated_nfces())
                            .collect::<Vec<_>>()
                    });
                });
                s.spawn(|_| {
                    cte_ctes = self
                        .groupby_cte_correlated_valid(&cte_info, InfoCte::get_same_model_cte_refs);
                });
                s.spawn(|_| {
                    cte_nfes =
                        self.groupby_cte_correlated_valid(&nfe_info, InfoCte::get_correlated_nfes);
                });
                s.spawn(|_| {
                    cte_nfces =
                        self.groupby_cte_correlated_valid(&nfe_info, InfoCte::get_correlated_nfces);
                });
            });

            // 3. Processamento Sequencial de Lógica de Negócio
            if arguments.exibir_chaves_nao_encontradas && arguments.filtro.is_none() {
                show_docs("CTe", &ctes_nao_encontrados.to_vec_sorted());
                show_docs("NFe", &nfes_nao_encontrados.to_vec_sorted());
            }

            // DSU compacto estratificado por modelo (57<->57, 64<->64, 67<->67)
            let comps = CteComponents::from_adj(cte_ctes.iter().map(|(k, v)| (k, v.iter())));
            drop(cte_ctes);

            let mut comp_nfes: Vec<HashSet<String>> = vec![HashSet::new(); comps.components.len()];
            let mut solo_nfes: HashMap<String, HashSet<String>> = HashMap::new();
            for (cte, mut nfes) in cte_nfes {
                nfes.retain(|doc| {
                    crate::ModeloDoc::from_chave(doc) == Some(crate::ModeloDoc::Nfe55)
                        && nfe_info.contains_key(&KeyDoc::new(doc, true))
                });
                if nfes.is_empty() {
                    continue;
                }
                if let Some(&comp_id) = comps.cte_to_comp.get(&cte) {
                    comp_nfes[comp_id].extend(nfes);
                } else {
                    solo_nfes.insert(cte, nfes);
                }
            }

            let mut comp_nfces: Vec<HashSet<String>> = vec![HashSet::new(); comps.components.len()];
            let mut solo_nfces: HashMap<String, HashSet<String>> = HashMap::new();
            for (cte, mut nfces) in cte_nfces {
                nfces.retain(|doc| {
                    crate::ModeloDoc::from_chave(doc) == Some(crate::ModeloDoc::Nfce65)
                        && nfe_info.contains_key(&KeyDoc::new(doc, true))
                });
                if nfces.is_empty() {
                    continue;
                }
                if let Some(&comp_id) = comps.cte_to_comp.get(&cte) {
                    comp_nfces[comp_id].extend(nfces);
                } else {
                    solo_nfces.insert(cte, nfces);
                }
            }

            let mut nfe_nfes: HashMap<String, HashSet<String>> = HashMap::new();
            let mut nfe_gtves_64: HashMap<String, HashSet<String>> = HashMap::new();
            let mut nfe_ctes_os_67: HashMap<String, HashSet<String>> = HashMap::new();

            for info in self.nfes.iter().filter(|i| i.is_valid()) {
                let Some(nfe_key) = info.nfe.as_ref() else {
                    continue;
                };
                let nfe_mod = crate::ModeloDoc::from_chave(nfe_key);

                for cte_ref in info.get_correlated_ctes() {
                    if cte_ref != *nfe_key && cte_info.contains_key(&KeyDoc::new(&cte_ref, true)) {
                        match nfe_mod {
                            Some(crate::ModeloDoc::Nfe55) => {
                                if let Some(&comp_id) = comps.cte_to_comp.get(&cte_ref) {
                                    comp_nfes[comp_id].insert(nfe_key.clone());
                                } else {
                                    solo_nfes
                                        .entry(cte_ref)
                                        .or_default()
                                        .insert(nfe_key.clone());
                                }
                            }
                            Some(crate::ModeloDoc::Nfce65) => {
                                if let Some(&comp_id) = comps.cte_to_comp.get(&cte_ref) {
                                    comp_nfces[comp_id].insert(nfe_key.clone());
                                } else {
                                    solo_nfces
                                        .entry(cte_ref)
                                        .or_default()
                                        .insert(nfe_key.clone());
                                }
                            }
                            _ => {}
                        }
                    }
                }
                for gtve_ref in info.get_correlated_gtves() {
                    if cte_info.contains_key(&KeyDoc::new(&gtve_ref, true)) {
                        nfe_gtves_64
                            .entry(nfe_key.clone())
                            .or_default()
                            .insert(gtve_ref);
                    }
                }
                for cte_os_ref in info.get_correlated_ctes_os() {
                    if cte_info.contains_key(&KeyDoc::new(&cte_os_ref, true)) {
                        nfe_ctes_os_67
                            .entry(nfe_key.clone())
                            .or_default()
                            .insert(cte_os_ref);
                    }
                }
                for other_nfe in info.get_same_model_nfe_refs() {
                    if other_nfe != *nfe_key
                        && nfe_info.contains_key(&KeyDoc::new(&other_nfe, true))
                    {
                        nfe_nfes
                            .entry(nfe_key.clone())
                            .or_default()
                            .insert(other_nfe.clone());
                        nfe_nfes
                            .entry(other_nfe)
                            .or_default()
                            .insert(nfe_key.clone());
                    }
                }
            }

            let mut nfe_ctes: HashMap<String, HashSet<String>> = HashMap::new();
            for (comp_id, nfes) in comp_nfes.iter().enumerate() {
                if nfes.is_empty() {
                    continue;
                }
                let members = &comps.components[comp_id];
                for nfe in nfes {
                    let target = match members
                        .first()
                        .and_then(|m| crate::ModeloDoc::from_chave(m))
                    {
                        Some(crate::ModeloDoc::Cte57) => nfe_ctes.entry(nfe.clone()).or_default(),
                        Some(crate::ModeloDoc::Gtve64) => {
                            nfe_gtves_64.entry(nfe.clone()).or_default()
                        }
                        Some(crate::ModeloDoc::CteOs67) => {
                            nfe_ctes_os_67.entry(nfe.clone()).or_default()
                        }
                        _ => continue,
                    };
                    target.extend(members.iter().cloned());
                }
            }
            for (cte, nfes) in &solo_nfes {
                let target_map = match crate::ModeloDoc::from_chave(cte) {
                    Some(crate::ModeloDoc::Cte57) => &mut nfe_ctes,
                    Some(crate::ModeloDoc::Gtve64) => &mut nfe_gtves_64,
                    Some(crate::ModeloDoc::CteOs67) => &mut nfe_ctes_os_67,
                    _ => continue,
                };
                for nfe in nfes {
                    target_map
                        .entry(nfe.clone())
                        .or_default()
                        .insert(cte.clone());
                }
            }
            for (comp_id, nfces) in comp_nfces.iter().enumerate() {
                if nfces.is_empty() {
                    continue;
                }
                let members = &comps.components[comp_id];
                for nfce in nfces {
                    match members
                        .first()
                        .and_then(|m| crate::ModeloDoc::from_chave(m))
                    {
                        Some(crate::ModeloDoc::Cte57) => nfe_ctes
                            .entry(nfce.clone())
                            .or_default()
                            .extend(members.iter().cloned()),
                        Some(crate::ModeloDoc::Gtve64) => nfe_gtves_64
                            .entry(nfce.clone())
                            .or_default()
                            .extend(members.iter().cloned()),
                        Some(crate::ModeloDoc::CteOs67) => nfe_ctes_os_67
                            .entry(nfce.clone())
                            .or_default()
                            .extend(members.iter().cloned()),
                        _ => {}
                    }
                }
            }
            for (cte, nfces) in &solo_nfces {
                let target_map = match crate::ModeloDoc::from_chave(cte) {
                    Some(crate::ModeloDoc::Cte57) => &mut nfe_ctes,
                    Some(crate::ModeloDoc::Gtve64) => &mut nfe_gtves_64,
                    Some(crate::ModeloDoc::CteOs67) => &mut nfe_ctes_os_67,
                    _ => continue,
                };
                for nfce in nfces {
                    target_map
                        .entry(nfce.clone())
                        .or_default()
                        .insert(cte.clone());
                }
            }

            if arguments.exibir_correlacoes {
                let mut cte_nfes_view: HashMap<String, HashSet<String>> = solo_nfes.clone();
                for (comp_id, nfes) in comp_nfes.iter().enumerate() {
                    if !nfes.is_empty() {
                        for m in &comps.components[comp_id] {
                            cte_nfes_view.insert(m.clone(), nfes.clone());
                        }
                    }
                }
                print_cte_nfes_map(&cte_nfes_view, &nfe_info, arguments);
                print_nfe_ctes_map(&nfe_ctes, &cte_info, arguments);
            }

            (
                comps,
                comp_nfes,
                solo_nfes,
                comp_nfces,
                solo_nfces,
                nfe_ctes,
                nfe_gtves_64,
                nfe_ctes_os_67,
                nfe_nfes,
            )
        };

        // 4. Atualização mútua em paralelo (estratificada por modelo)
        {
            let nfe_info = Self::groupby_info_ref(&self.nfes, |info| {
                info.nfe
                    .as_ref()
                    .map(|nfe| KeyDoc::new(nfe, info.is_valid()))
            });
            let buckets = CteCorrelationBuckets {
                comps: &comps,
                comp_nfes: &comp_nfes,
                solo_nfes: &solo_nfes,
                comp_nfces: &comp_nfces,
                solo_nfces: &solo_nfces,
            };
            Self::apply_nfes_to_ctes(&mut self.ctes, &buckets, &nfe_info, arguments);
        }
        {
            let cte_info = Self::groupby_info_ref(&self.ctes, |info| {
                info.cte
                    .as_ref()
                    .map(|cte| KeyDoc::new(cte, info.is_valid()))
            });
            Self::apply_ctes_to_nfes(
                &mut self.nfes,
                &nfe_ctes,
                &nfe_gtves_64,
                &nfe_ctes_os_67,
                &nfe_nfes,
                &cte_info,
                arguments,
            );
        }
    }

    fn apply_nfes_to_ctes<T: Borrow<InfoNfe> + Sync>(
        ctes: &mut [InfoCte],
        buckets: &CteCorrelationBuckets<'_>,
        nfe_info: &BTreeMap<KeyDoc, Vec<T>>,
        arguments: &Arguments,
    ) {
        let need_item_aggregations = !arguments.receita || arguments.exibir_correlacoes;
        let comp_cached: Vec<CachedCompNfeSummary> = buckets
            .comp_nfes
            .par_iter()
            .map(|nfes| {
                if nfes.is_empty() {
                    None
                } else if need_item_aggregations {
                    Some((
                        nfes.to_vec_sorted(),
                        get_nfes_grouped_by_ncm_description(nfes, nfe_info, arguments),
                        get_total_value_nfes(nfes, nfe_info),
                    ))
                } else {
                    Some((nfes.to_vec_sorted(), Vec::new(), None))
                }
            })
            .collect();

        ctes.par_iter_mut()
            .filter(|info| info.is_valid())
            .for_each(|info| {
                if let Some(&comp_id) = info
                    .cte
                    .as_ref()
                    .and_then(|cte| buckets.comps.cte_to_comp.get(cte))
                {
                    info.merge_related_ctes(&buckets.comps.components[comp_id]);

                    if let Some((nfes_sorted, ncm_desc, total_val)) = &comp_cached[comp_id] {
                        info.nfes = nfes_sorted.clone();
                        info.ncm_descricao = ncm_desc.clone();
                        info.valor_total_nfes = *total_val;
                    }
                    if !buckets.comp_nfces[comp_id].is_empty() {
                        info.nfces_65 = buckets.comp_nfces[comp_id].to_vec_sorted();
                    }
                } else {
                    if let Some(nfes) = info.cte.as_ref().and_then(|cte| buckets.solo_nfes.get(cte))
                    {
                        info.nfes = nfes.to_vec_sorted();
                        if need_item_aggregations {
                            info.ncm_descricao =
                                get_nfes_grouped_by_ncm_description(nfes, nfe_info, arguments);
                            info.valor_total_nfes = get_total_value_nfes(nfes, nfe_info);
                        }
                    }
                    if let Some(nfces) = info
                        .cte
                        .as_ref()
                        .and_then(|cte| buckets.solo_nfces.get(cte))
                    {
                        info.nfces_65 = nfces.to_vec_sorted();
                    }
                }
                info.sync_model_collections();
            });
    }

    fn apply_ctes_to_nfes<T: Borrow<InfoCte> + Sync>(
        nfes: &mut [InfoNfe],
        nfe_ctes: &HashMap<String, HashSet<String>>,
        nfe_gtves_64: &HashMap<String, HashSet<String>>,
        nfe_ctes_os_67: &HashMap<String, HashSet<String>>,
        nfe_nfes: &HashMap<String, HashSet<String>>,
        cte_info: &BTreeMap<KeyDoc, Vec<T>>,
        arguments: &Arguments,
    ) {
        let need_item_aggregations = !arguments.receita || arguments.exibir_correlacoes;
        nfes.par_iter_mut()
            .filter(|info| info.is_valid())
            .for_each(|info| {
                if let Some(ctes) = info.nfe.as_ref().and_then(|nfe| nfe_ctes.get(nfe)) {
                    info.merge_ctes(ctes);
                    if need_item_aggregations {
                        info.tomadores = get_ctes_grouped_by_payer(ctes, cte_info, arguments);
                        info.valor_total_ctes = get_total_value_ctes(ctes, cte_info);
                    }
                }
                if let Some(gtves) = info.nfe.as_ref().and_then(|nfe| nfe_gtves_64.get(nfe)) {
                    info.gtves_64 = gtves.to_vec_sorted();
                }
                if let Some(ctes_os) = info.nfe.as_ref().and_then(|nfe| nfe_ctes_os_67.get(nfe)) {
                    info.ctes_os_67 = ctes_os.to_vec_sorted();
                }
                if let Some(rel_nfes) = info.nfe.as_ref().and_then(|nfe| nfe_nfes.get(nfe)) {
                    info.merge_related_nfes(rel_nfes);
                }
                info.sync_model_collections();
            });
    }

    /// Salva as chaves de CT-e apuradas em arquivos particionados de texto.
    pub fn print_ctes(
        &self,
        filename: &str,
        size: usize,
    ) -> XmlParserResult<Vec<(PathBuf, usize)>> {
        let chaves = self.ctes.get_chaves();
        print_chaves(&chaves, filename, size)
    }

    /// Salva as chaves de NF-e apuradas em arquivos particionados de texto.
    pub fn print_nfes(
        &self,
        filename: &str,
        size: usize,
    ) -> XmlParserResult<Vec<(PathBuf, usize)>> {
        let chaves = self.nfes.get_chaves();
        print_chaves(&chaves, filename, size)
    }
}

/// Comparador contábil canônico para [`InfoNfe`] (zero-allocation).
pub fn cmp_info_nfe(a: &InfoNfe, b: &InfoNfe) -> Ordering {
    a.emitente_cnpj
        .cmp(&b.emitente_cnpj)
        .then_with(|| a.emitente_cpf.cmp(&b.emitente_cpf))
        .then_with(|| a.data_emissao.cmp(&b.data_emissao))
        .then_with(|| a.nfe.cmp(&b.nfe))
        .then_with(|| a.n_item.cmp(&b.n_item))
}

/// Comparador contábil canônico para [`InfoCte`] (zero-allocation).
pub fn cmp_info_cte(a: &InfoCte, b: &InfoCte) -> Ordering {
    a.emitente_cnpj
        .cmp(&b.emitente_cnpj)
        .then_with(|| a.emitente_cpf.cmp(&b.emitente_cpf))
        .then_with(|| a.remetente_cnpj.cmp(&b.remetente_cnpj))
        .then_with(|| a.remetente_cpf.cmp(&b.remetente_cpf))
        .then_with(|| a.destinatario_cnpj.cmp(&b.destinatario_cnpj))
        .then_with(|| a.destinatario_cpf.cmp(&b.destinatario_cpf))
        .then_with(|| a.expedidor_cnpj.cmp(&b.expedidor_cnpj))
        .then_with(|| a.expedidor_cpf.cmp(&b.expedidor_cpf))
        .then_with(|| a.recebedor_cnpj.cmp(&b.recebedor_cnpj))
        .then_with(|| a.recebedor_cpf.cmp(&b.recebedor_cpf))
        .then_with(|| a.data_emissao.cmp(&b.data_emissao))
        .then_with(|| a.cte.cmp(&b.cte))
}

/// Comparador contábil canônico para [`InfoEFinanceira`] (zero-allocation).
pub fn cmp_info_efin(a: &InfoEFinanceira, b: &InfoEFinanceira) -> Ordering {
    a.cnpj_do_declarante
        .cmp(&b.cnpj_do_declarante)
        .then_with(|| a.ni_do_declarado.cmp(&b.ni_do_declarado))
        .then_with(|| a.ano_mes_caixa.cmp(&b.ano_mes_caixa))
        .then_with(|| a.num_conta.cmp(&b.num_conta))
        .then_with(|| a.id.cmp(&b.id))
}

/// Salva um conjunto de chaves únicas ordenadas em blocos de até `size` linhas,
/// retornando os caminhos gerados e a quantidade de chaves gravadas em cada arquivo.
pub fn print_chaves(
    all_keys: &BTreeSet<String>,
    filename: &str,
    size: usize,
) -> XmlParserResult<Vec<(PathBuf, usize)>> {
    let mut generated = Vec::new();
    for (index, chaves) in all_keys.iter().chunks(size).into_iter().enumerate() {
        let file_txt = PathBuf::from(format!("{filename}-{:05}.txt", index + 1));
        let mut output = File::create(&file_txt)?;
        let mut count = 0usize;
        for chave in chaves {
            writeln!(output, "{chave}")?;
            count += 1;
        }
        generated.push((file_txt, count));
    }
    Ok(generated)
}

fn print_cte_nfes_map<T: Borrow<InfoNfe> + Sync>(
    cte_nfes: &HashMap<String, HashSet<String>>,
    nfe_info: &BTreeMap<KeyDoc, Vec<T>>,
    arguments: &Arguments,
) {
    println!("cte_nfes:");
    cte_nfes
        .iter()
        .sorted_by_key(|tuple| tuple.0)
        .for_each(|(cte, nfes)| {
            println!(
                "{cte}: {:>2} {:?} ; Valor Total = {} ; NCMs: {:?}",
                nfes.len(),
                nfes.to_vec_sorted(),
                get_total_value_nfes(nfes, nfe_info).unwrap_or_default(),
                get_nfes_grouped_by_ncm_description(nfes, nfe_info, arguments),
            )
        });
    println!("cte_nfes.len(): {}\n", cte_nfes.len());
}

fn print_nfe_ctes_map<T: Borrow<InfoCte> + Sync>(
    nfe_ctes: &HashMap<String, HashSet<String>>,
    cte_info: &BTreeMap<KeyDoc, Vec<T>>,
    arguments: &Arguments,
) {
    println!("nfe_ctes:");
    nfe_ctes
        .iter()
        .sorted_by_key(|tuple| tuple.0)
        .for_each(|(nfe, ctes)| {
            println!(
                "{nfe}: {:>2} {:?} ; Valor Total = {} ; Tomadores: {:?}",
                ctes.len(),
                ctes.to_vec_sorted(),
                get_total_value_ctes(ctes, cte_info).unwrap_or_default(),
                get_ctes_grouped_by_payer(ctes, cte_info, arguments),
            )
        });
    println!("nfe_ctes.len(): {}\n", nfe_ctes.len());
}

pub fn show_docs(doc_tipo: &str, docs: &[String]) {
    let size = docs.len();

    if size > 1 {
        println!("{size} {doc_tipo}s não encontrados:");
    } else {
        println!("{size} {doc_tipo} não encontrado:");
    }

    docs.iter().for_each(|doc| {
        println!("{doc}");
    });

    println!();
}

#[cfg(test)]
mod tests_docs_fiscais {
    use super::*;
    use clap::Parser;

    #[test]
    fn test_correlacoes_bidirecionais_cte_nfe_e_nfe_nfe() {
        let k_cte_1 = "35260111111111000191570010000000011000000011".to_string();
        let k_cte_2 = "35260111111111000191570010000000021000000022".to_string();
        let k_nfe_a = "35260122222222000191550010000000101000000101".to_string();
        let k_nfe_b = "35260122222222000191550010000000111000000112".to_string();

        // CTe 1 referencia CTe 2; NFe A referencia CTe 1 e NFe B (sem que CTe 1 cite NFe A).
        let cte1 = InfoCte {
            cte: Some(k_cte_1.clone()),
            cte_complementar: vec![k_cte_2.clone()],
            valor_total: Some(150.0),
            ..Default::default()
        };
        let cte2 = InfoCte {
            cte: Some(k_cte_2.clone()),
            valor_total: Some(50.0),
            ..Default::default()
        };
        let nfe_a = InfoNfe {
            nfe: Some(k_nfe_a.clone()),
            n_item: Some(1),
            v_prod: Some(1000.0),
            ctes: vec![k_cte_1.clone()],
            nfes_relacionadas: vec![k_nfe_b.clone()],
            ..Default::default()
        };
        let nfe_b = InfoNfe {
            nfe: Some(k_nfe_b.clone()),
            n_item: Some(1),
            v_prod: Some(500.0),
            ..Default::default()
        };

        let mut docs = ColecaoFiscal {
            ctes: vec![cte1, cte2],
            nfes: vec![nfe_a, nfe_b],
            ..Default::default()
        };
        let args = Arguments::parse_from(["read-xml"]);
        docs.get_correlations(&args);

        // Ambos CTes da componente recebem NFe A e conhecem-se mutuamente
        let c1 = docs
            .ctes
            .iter()
            .find(|c| c.cte.as_ref() == Some(&k_cte_1))
            .unwrap();
        let c2 = docs
            .ctes
            .iter()
            .find(|c| c.cte.as_ref() == Some(&k_cte_2))
            .unwrap();
        assert_eq!(c1.nfes, vec![k_nfe_a.clone()]);
        assert_eq!(c2.nfes, vec![k_nfe_a.clone()]);
        assert_eq!(c2.cte_complementar, vec![k_cte_1.clone()]);

        // NFe A conhece os 2 CTes e NFe B; NFe B conhece NFe A
        let na = docs
            .nfes
            .iter()
            .find(|n| n.nfe.as_ref() == Some(&k_nfe_a))
            .unwrap();
        let nb = docs
            .nfes
            .iter()
            .find(|n| n.nfe.as_ref() == Some(&k_nfe_b))
            .unwrap();
        assert_eq!(na.ctes, vec![k_cte_1.clone(), k_cte_2.clone()]);
        assert_eq!(na.nfes_relacionadas, vec![k_nfe_b.clone()]);
        assert_eq!(na.valor_total_ctes, Some(200.0));
        assert_eq!(nb.nfes_relacionadas, vec![k_nfe_a]);
    }

    #[test]
    fn test_correlacoes_ignoram_cte_cancelado_no_grafo() {
        let k_cte_1 = "35260111111111000191570010000000011000000011".to_string();
        let k_cte_2 = "35260111111111000191570010000000021000000022".to_string();
        let k_cte_canc = "35260111111111000191570010000000031000000033".to_string();
        let k_nfe_a = "35260122222222000191550010000000101000000101".to_string();
        let k_nfe_extra = "35260122222222000191550010000000111000000112".to_string();

        let cte1 = InfoCte {
            cte: Some(k_cte_1.clone()),
            nfes_vinculados: vec![k_nfe_a.clone()],
            valor_total: Some(150.0),
            ..Default::default()
        };
        let cte2 = InfoCte {
            cte: Some(k_cte_2.clone()),
            cte_anteriores: vec![k_cte_1.clone()],
            valor_total: Some(50.0),
            ..Default::default()
        };
        let cte_canc = InfoCte {
            cte: Some(k_cte_canc.clone()),
            cancelado: Some("Sim".to_string()),
            cte_anteriores: vec![k_cte_1.clone()],
            nfes_vinculados: vec![k_nfe_extra.clone()],
            valor_total: Some(90.0),
            ..Default::default()
        };
        let nfe_a = InfoNfe {
            nfe: Some(k_nfe_a.clone()),
            n_item: Some(1),
            v_prod: Some(1000.0),
            ..Default::default()
        };
        let nfe_extra = InfoNfe {
            nfe: Some(k_nfe_extra.clone()),
            n_item: Some(1),
            v_prod: Some(500.0),
            ..Default::default()
        };

        let mut docs = ColecaoFiscal {
            ctes: vec![cte1, cte2, cte_canc],
            nfes: vec![nfe_a, nfe_extra],
            ..Default::default()
        };
        let args = Arguments::parse_from(["read-xml"]);
        docs.get_correlations(&args);

        let c1 = docs
            .ctes
            .iter()
            .find(|c| c.cte.as_ref() == Some(&k_cte_1))
            .unwrap();
        let c2 = docs
            .ctes
            .iter()
            .find(|c| c.cte.as_ref() == Some(&k_cte_2))
            .unwrap();
        let cc = docs
            .ctes
            .iter()
            .find(|c| c.cte.as_ref() == Some(&k_cte_canc))
            .unwrap();
        let na = docs
            .nfes
            .iter()
            .find(|n| n.nfe.as_ref() == Some(&k_nfe_a))
            .unwrap();
        let ne = docs
            .nfes
            .iter()
            .find(|n| n.nfe.as_ref() == Some(&k_nfe_extra))
            .unwrap();

        assert_eq!(c1.cte_complementar, vec![k_cte_2.clone()]);
        assert_eq!(c1.nfes, vec![k_nfe_a.clone()]);
        assert!(c2.cte_complementar.is_empty());
        assert_eq!(c2.nfes, vec![k_nfe_a]);
        assert!(cc.cte_complementar.is_empty());
        assert!(cc.nfes.is_empty());
        assert_eq!(na.ctes, vec![k_cte_1, k_cte_2]);
        assert!(ne.ctes.is_empty());
    }
}
