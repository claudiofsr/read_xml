//! Grafo DSU independente de auditoria CT-e <-> CT-e e CT-e <-> NF-e.
//!
//! Reutiliza `for_each_xml`, `peek_root_tag_bytes`, `get_xml_serialized_from_bytes`
//! e `CteComponents` do projeto sem acoplar logica de auditoria em `src/core/graph.rs`.

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::Mutex,
};

use crate::{
    Arguments, CteComponents, Information, for_each_xml, get_xml_serialized_from_bytes,
    peek_root_tag_bytes,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CteAuditGraphEntry {
    pub valid: bool,
    pub direct_ctes: BTreeSet<String>,
    pub direct_nfes: BTreeSet<String>,
    pub expected_ctes: BTreeSet<String>,
    pub expected_nfes: BTreeSet<String>,
    pub expected_nfces_65: BTreeSet<String>,
    pub expected_gtves_64: BTreeSet<String>,
    pub expected_ctes_os_67: BTreeSet<String>,
    pub referencias_por_modelo: BTreeMap<crate::ModeloDoc, BTreeSet<String>>,
}

pub type CteAuditGraph = HashMap<String, CteAuditGraphEntry>;

const AUDIT_NFE_REF_HINTS: [&[u8]; 7] = [
    b"refCTe",
    b"chCTe",
    b"DFeReferenciado",
    b"refDFeAnt",
    b"pagAnt",
    b"gPagAntecipado",
    b"chCTeRef",
];

const AUDIT_CANCEL_HINTS: [&[u8]; 6] = [
    b">101<", b">151<", b">155<", b"110111", b"110112", b"cancNFe",
];

#[derive(Default, Clone)]
struct CteScannedRefs {
    canceled: bool,
    same_model_ctes: BTreeSet<String>,
    nfes_55: BTreeSet<String>,
    nfces_65: BTreeSet<String>,
    gtves_64: BTreeSet<String>,
    ctes_os_67: BTreeSet<String>,
    referencias_por_modelo: BTreeMap<crate::ModeloDoc, BTreeSet<String>>,
}

#[derive(Default)]
struct AuditGraphScan {
    ctes: HashMap<String, CteScannedRefs>,
    canc_ctes: HashSet<String>,
    canc_nfes: HashSet<String>,
    ev_cte_links: HashMap<String, (BTreeSet<String>, BTreeSet<String>)>,
    nfe_to_ctes: HashMap<String, (bool, BTreeSet<String>)>,
}

#[inline]
fn bytes_match_any(raw: &[u8], hints: &[&[u8]]) -> bool {
    hints.iter().any(|h| raw.windows(h.len()).any(|w| w == *h))
}

#[inline]
fn norm_key_44(raw: &str) -> Option<String> {
    crate::Chave::from_raw(raw.trim()).map(|c| c.to_string())
}

/// Constroi o grafo DSU CT-e <-> CT-e e CT-e <-> NF-e em paralelo via `for_each_xml` e `CteComponents`.
pub fn construir_grafo_cte_audit(
    source_paths: &[PathBuf],
    nfe_princ_keys: &HashSet<String>,
    parser_args: &Arguments,
) -> CteAuditGraph {
    let scan_mutex = Mutex::new(AuditGraphScan::default());

    let _ = for_each_xml(source_paths, None, |label, raw| {
        let Ok(Some(root_tag)) = peek_root_tag_bytes(raw) else {
            return;
        };

        let is_utf16 = raw.starts_with(b"\xff\xfe") || raw.starts_with(b"\xfe\xff");
        let process = match root_tag.as_str() {
            "cteProc" | "CTe" | "GTVeProc" | "GTVe" | "cteSimpProc" | "CTeSimp" | "cteOSProc"
            | "CTeOS" | "procEventoCTe" | "eventoCTe" | "procCancCTe" => true,
            "nfeProc" | "NFe" | "procEventoNFe" | "evento" | "procCancNFe" => {
                is_utf16
                    || bytes_match_any(raw, &AUDIT_NFE_REF_HINTS)
                    || bytes_match_any(raw, &AUDIT_CANCEL_HINTS)
            }
            _ => false,
        };
        if !process {
            return;
        }

        let Some(info) = get_xml_serialized_from_bytes(label, raw, parser_args) else {
            return;
        };

        if let Ok(mut scan) = scan_mutex.lock() {
            match info {
                Information::Cte(cte) => {
                    if let Some(ch) = cte.cte.as_deref().and_then(norm_key_44) {
                        let same_model_ctes: BTreeSet<String> = cte
                            .get_same_model_cte_refs()
                            .into_iter()
                            .filter_map(|k| norm_key_44(&k))
                            .filter(|k| k != &ch)
                            .collect();
                        let nfes_55: BTreeSet<String> = cte
                            .get_correlated_nfes()
                            .into_iter()
                            .filter_map(|k| norm_key_44(&k))
                            .collect();
                        let nfces_65: BTreeSet<String> = cte
                            .get_correlated_nfces()
                            .into_iter()
                            .filter_map(|k| norm_key_44(&k))
                            .collect();
                        let gtves_64: BTreeSet<String> = cte
                            .get_correlated_gtves()
                            .into_iter()
                            .filter_map(|k| norm_key_44(&k))
                            .filter(|k| k != &ch)
                            .collect();
                        let ctes_os_67: BTreeSet<String> = cte
                            .get_correlated_ctes_os()
                            .into_iter()
                            .filter_map(|k| norm_key_44(&k))
                            .filter(|k| k != &ch)
                            .collect();
                        scan.ctes.insert(
                            ch,
                            CteScannedRefs {
                                canceled: cte.is_canceled(),
                                same_model_ctes,
                                nfes_55,
                                nfces_65,
                                gtves_64,
                                ctes_os_67,
                                referencias_por_modelo: cte.referencias_por_modelo,
                            },
                        );
                    }
                }
                Information::EventoCte(ev) => {
                    if let Some(ch) = ev.cte.as_deref().and_then(norm_key_44) {
                        if ev.cancelado {
                            scan.canc_ctes.insert(ch.clone());
                        }
                        let ec: BTreeSet<String> = ev
                            .get_ctes()
                            .into_iter()
                            .filter_map(|k| norm_key_44(&k))
                            .filter(|k| k != &ch)
                            .collect();
                        let en: BTreeSet<String> = ev
                            .nfes_vinculadas
                            .into_iter()
                            .filter_map(|k| norm_key_44(&k))
                            .collect();
                        if !ec.is_empty() || !en.is_empty() {
                            let entry = scan.ev_cte_links.entry(ch).or_default();
                            entry.0.extend(ec);
                            entry.1.extend(en);
                        }
                    }
                }
                Information::CancelamentoCte(canc) => {
                    if canc.cancelado
                        && let Some(ch) = canc.cte.as_deref().and_then(norm_key_44)
                    {
                        scan.canc_ctes.insert(ch);
                    }
                }
                Information::Nfe(items) => {
                    if let Some(first) = items.first()
                        && let Some(ch) = first.nfe.as_deref().and_then(norm_key_44)
                    {
                        if first.is_canceled() {
                            scan.canc_nfes.insert(ch.clone());
                        }
                        let c_refs: BTreeSet<String> = first
                            .ctes
                            .iter()
                            .filter_map(|k| norm_key_44(k))
                            .filter(|k| k != &ch)
                            .collect();
                        if !c_refs.is_empty() {
                            scan.nfe_to_ctes.insert(ch, (first.is_canceled(), c_refs));
                        }
                    }
                }
                Information::EventoNfe(ev) => {
                    if let Some(ch) = ev.nfe.as_deref().and_then(norm_key_44) {
                        if ev.cancelado {
                            scan.canc_nfes.insert(ch.clone());
                        }
                        if let Some(cte_rel) = ev.cte_relacionado.as_deref().and_then(norm_key_44) {
                            let entry = scan
                                .nfe_to_ctes
                                .entry(ch)
                                .or_insert((false, BTreeSet::new()));
                            entry.1.insert(cte_rel);
                        }
                    }
                }
                Information::CancelamentoNfe(canc) => {
                    if canc.cancelado
                        && let Some(ch) = canc.nfe.as_deref().and_then(norm_key_44)
                    {
                        scan.canc_nfes.insert(ch);
                    }
                }
                Information::EFinanceira(_) | Information::None => {}
            }
        }
    });

    let mut scan = scan_mutex.into_inner().unwrap_or_default();
    for (ch, (ec, en)) in scan.ev_cte_links {
        let ch_mod = crate::ModeloDoc::from_chave(&ch);
        if let Some(refs) = scan.ctes.get_mut(&ch) {
            for k in ec {
                match crate::ModeloDoc::from_chave(&k) {
                    m if m.is_some() && m == ch_mod => {
                        refs.same_model_ctes.insert(k);
                    }
                    Some(crate::ModeloDoc::Gtve64) => {
                        refs.gtves_64.insert(k);
                    }
                    Some(crate::ModeloDoc::CteOs67) => {
                        refs.ctes_os_67.insert(k);
                    }
                    _ => {}
                }
            }
            for k in en {
                match crate::ModeloDoc::from_chave(&k) {
                    Some(crate::ModeloDoc::Nfe55) => {
                        refs.nfes_55.insert(k);
                    }
                    Some(crate::ModeloDoc::Nfce65) => {
                        refs.nfces_65.insert(k);
                    }
                    _ => {}
                }
            }
        }
    }

    let valid_ctes: HashSet<String> = scan
        .ctes
        .iter()
        .filter(|(ch, refs)| !refs.canceled && !scan.canc_ctes.contains(*ch))
        .map(|(ch, _)| ch.clone())
        .collect();

    let valid_nfes: HashSet<String> = nfe_princ_keys
        .iter()
        .filter(|k| {
            !scan.canc_nfes.contains(*k) && !scan.nfe_to_ctes.get(*k).is_some_and(|(c, _)| *c)
        })
        .cloned()
        .collect();

    // DSU estritamente estratificado por ModeloDoc (57<->57, 64<->64, 67<->67)
    let mut cte_adj: HashMap<&String, Vec<&String>> = HashMap::new();
    for ch in &valid_ctes {
        let ch_mod = crate::ModeloDoc::from_chave(ch);
        if let Some(refs) = scan.ctes.get(ch) {
            let neighbors: Vec<&String> = refs
                .same_model_ctes
                .iter()
                .filter(|r| crate::ModeloDoc::from_chave(r) == ch_mod && valid_ctes.contains(*r))
                .collect();
            if !neighbors.is_empty() {
                cte_adj.insert(ch, neighbors);
            }
        }
    }

    let comps = CteComponents::from_adj(cte_adj);
    let mut comp_valid_nfes_55: Vec<BTreeSet<String>> =
        vec![BTreeSet::new(); comps.components.len()];
    let mut solo_valid_nfes_55: HashMap<String, BTreeSet<String>> = HashMap::new();
    let mut comp_valid_nfces_65: Vec<BTreeSet<String>> =
        vec![BTreeSet::new(); comps.components.len()];
    let mut solo_valid_nfces_65: HashMap<String, BTreeSet<String>> = HashMap::new();

    for ch in &valid_ctes {
        if let Some(refs) = scan.ctes.get(ch) {
            for n in &refs.nfes_55 {
                if valid_nfes.contains(n) {
                    if let Some(&comp_id) = comps.cte_to_comp.get(ch) {
                        comp_valid_nfes_55[comp_id].insert(n.clone());
                    } else {
                        solo_valid_nfes_55
                            .entry(ch.clone())
                            .or_default()
                            .insert(n.clone());
                    }
                }
            }
            for n in &refs.nfces_65 {
                if valid_nfes.contains(n) {
                    if let Some(&comp_id) = comps.cte_to_comp.get(ch) {
                        comp_valid_nfces_65[comp_id].insert(n.clone());
                    } else {
                        solo_valid_nfces_65
                            .entry(ch.clone())
                            .or_default()
                            .insert(n.clone());
                    }
                }
            }
        }
    }

    for (n, (_, c_refs)) in &scan.nfe_to_ctes {
        if !valid_nfes.contains(n) {
            continue;
        }
        let n_mod = crate::ModeloDoc::from_chave(n);
        for ch in c_refs {
            if !valid_ctes.contains(ch)
                || crate::ModeloDoc::from_chave(ch) != Some(crate::ModeloDoc::Cte57)
            {
                continue;
            }
            match n_mod {
                Some(crate::ModeloDoc::Nfe55) => {
                    if let Some(&comp_id) = comps.cte_to_comp.get(ch) {
                        comp_valid_nfes_55[comp_id].insert(n.clone());
                    } else {
                        solo_valid_nfes_55
                            .entry(ch.clone())
                            .or_default()
                            .insert(n.clone());
                    }
                }
                Some(crate::ModeloDoc::Nfce65) => {
                    if let Some(&comp_id) = comps.cte_to_comp.get(ch) {
                        comp_valid_nfces_65[comp_id].insert(n.clone());
                    } else {
                        solo_valid_nfces_65
                            .entry(ch.clone())
                            .or_default()
                            .insert(n.clone());
                    }
                }
                _ => {}
            }
        }
    }

    let mut grafo = CteAuditGraph::with_capacity(scan.ctes.len());
    for (ch, refs) in scan.ctes {
        let is_valid = valid_ctes.contains(&ch);
        let (expected_ctes, expected_nfes, expected_nfces_65) = if is_valid {
            if let Some(&comp_id) = comps.cte_to_comp.get(&ch) {
                let mut ce: BTreeSet<String> = comps.components[comp_id].iter().cloned().collect();
                ce.extend(refs.same_model_ctes.iter().cloned());
                ce.remove(&ch);
                let mut ne55 = refs.nfes_55.clone();
                ne55.extend(comp_valid_nfes_55[comp_id].iter().cloned());
                let mut ne65 = refs.nfces_65.clone();
                ne65.extend(comp_valid_nfces_65[comp_id].iter().cloned());
                (ce, ne55, ne65)
            } else {
                let mut ce = refs.same_model_ctes.clone();
                ce.remove(&ch);
                let mut ne55 = refs.nfes_55.clone();
                if let Some(extra) = solo_valid_nfes_55.get(&ch) {
                    ne55.extend(extra.iter().cloned());
                }
                let mut ne65 = refs.nfces_65.clone();
                if let Some(extra) = solo_valid_nfces_65.get(&ch) {
                    ne65.extend(extra.iter().cloned());
                }
                (ce, ne55, ne65)
            }
        } else {
            let mut ce = refs.same_model_ctes.clone();
            ce.remove(&ch);
            (ce, refs.nfes_55.clone(), refs.nfces_65.clone())
        };

        let expected_gtves_64 = refs
            .gtves_64
            .into_iter()
            .filter(|k| valid_ctes.contains(k))
            .collect();
        let expected_ctes_os_67 = refs
            .ctes_os_67
            .into_iter()
            .filter(|k| valid_ctes.contains(k))
            .collect();

        grafo.insert(
            ch,
            CteAuditGraphEntry {
                valid: is_valid,
                direct_ctes: refs.same_model_ctes,
                direct_nfes: refs.nfes_55,
                expected_ctes,
                expected_nfes,
                expected_nfces_65,
                expected_gtves_64,
                expected_ctes_os_67,
                referencias_por_modelo: refs.referencias_por_modelo,
            },
        );
    }

    grafo
}

/// Conta quantas componentes transitivas com 2 ou mais CT-es existem no grafo de auditoria.
pub fn count_nontrivial_audit_components(grafo: &CteAuditGraph) -> usize {
    let mut adj: HashMap<&String, Vec<&String>> = HashMap::new();
    for (k, v) in grafo {
        if v.valid {
            let nbrs: Vec<&String> = v
                .expected_ctes
                .iter()
                .filter(|c| grafo.get(*c).is_some_and(|e| e.valid))
                .collect();
            if !nbrs.is_empty() {
                adj.insert(k, nbrs);
            }
        }
    }
    CteComponents::from_adj(adj).components.len()
}
