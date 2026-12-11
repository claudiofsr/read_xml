//! Grafo DSU independente de auditoria CT-e <-> CT-e e CT-e <-> NF-e.
//!
//! Reutiliza `for_each_xml`, `peek_root_tag_bytes`, `get_xml_serialized_from_bytes`
//! e `CteComponents` do projeto sem acoplar logica de auditoria em `src/core/graph.rs`.

use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet},
    path::PathBuf,
    sync::Mutex,
};

use crate::{
    Arguments, CteComponents, Information, for_each_xml, get_xml_serialized_from_bytes,
    peek_root_tag_bytes,
};

#[derive(Debug, Clone)]
pub struct CteAuditGraphEntry {
    pub valid: bool,
    pub direct_ctes: BTreeSet<String>,
    pub direct_nfes: BTreeSet<String>,
    pub expected_ctes: BTreeSet<String>,
    pub expected_nfes: BTreeSet<String>,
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

#[derive(Default)]
struct AuditGraphScan {
    ctes: HashMap<String, (bool, BTreeSet<String>, BTreeSet<String>)>,
    canc_ctes: HashSet<String>,
    canc_nfes: HashSet<String>,
    ev_cte_links: HashMap<String, (BTreeSet<String>, BTreeSet<String>)>,
    nfe_to_ctes: HashMap<String, (bool, BTreeSet<String>)>,
}

impl AuditGraphScan {
    fn merge(&mut self, other: Self) {
        self.ctes.extend(other.ctes);
        self.canc_ctes.extend(other.canc_ctes);
        self.canc_nfes.extend(other.canc_nfes);
        for (ch, (ec, en)) in other.ev_cte_links {
            let entry = self.ev_cte_links.entry(ch).or_default();
            entry.0.extend(ec);
            entry.1.extend(en);
        }
        for (ch, (canc, c_refs)) in other.nfe_to_ctes {
            let entry = self
                .nfe_to_ctes
                .entry(ch)
                .or_insert((false, BTreeSet::new()));
            entry.0 |= canc;
            entry.1.extend(c_refs);
        }
    }
}

#[inline]
fn bytes_match_any(raw: &[u8], hints: &[&[u8]]) -> bool {
    hints.iter().any(|h| raw.windows(h.len()).any(|w| w == *h))
}

#[inline]
fn norm_key_44(raw: &str) -> Option<String> {
    let k = crate::normalize_key(raw)?;
    (k.len() == 44 && k.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(k)
}

/// Constroi o grafo DSU CT-e <-> CT-e e CT-e <-> NF-e em paralelo via `for_each_xml` e `CteComponents`.
pub fn construir_grafo_cte_audit(
    source_paths: &[PathBuf],
    nfe_princ_keys: &HashSet<String>,
    parser_args: &Arguments,
) -> CteAuditGraph {
    thread_local! {
        static LOCAL_SCAN: RefCell<Option<AuditGraphScan>> = const { RefCell::new(None) };
    }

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

        LOCAL_SCAN.with(|cell| {
            let mut opt = cell.borrow_mut();
            let scan = opt.get_or_insert_with(AuditGraphScan::default);
            match info {
                Information::Cte(cte) => {
                    if let Some(ch) = cte.cte.as_deref().and_then(norm_key_44) {
                        let c_refs: BTreeSet<String> = cte
                            .get_correlated_ctes()
                            .into_iter()
                            .filter_map(|k| norm_key_44(&k))
                            .filter(|k| k != &ch)
                            .collect();
                        let n_refs: BTreeSet<String> = cte
                            .get_correlated_nfes()
                            .into_iter()
                            .filter_map(|k| norm_key_44(&k))
                            .collect();
                        scan.ctes.insert(ch, (cte.is_canceled(), c_refs, n_refs));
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
        });
    });

    let global_mutex = Mutex::new(AuditGraphScan::default());
    rayon::broadcast(|_| {
        LOCAL_SCAN.with(|cell| {
            if let Some(local) = cell.borrow_mut().take()
                && let Ok(mut g) = global_mutex.lock()
            {
                g.merge(local);
            }
        });
    });
    LOCAL_SCAN.with(|cell| {
        if let Some(local) = cell.borrow_mut().take()
            && let Ok(mut g) = global_mutex.lock()
        {
            g.merge(local);
        }
    });

    let mut scan = global_mutex.into_inner().unwrap_or_default();
    for (ch, (ec, en)) in scan.ev_cte_links {
        if let Some((_, c_refs, n_refs)) = scan.ctes.get_mut(&ch) {
            c_refs.extend(ec);
            n_refs.extend(en);
        }
    }

    let valid_ctes: HashSet<String> = scan
        .ctes
        .iter()
        .filter(|(ch, (canc, _, _))| !*canc && !scan.canc_ctes.contains(*ch))
        .map(|(ch, _)| ch.clone())
        .collect();

    let valid_nfes: HashSet<String> = nfe_princ_keys
        .iter()
        .filter(|k| {
            !scan.canc_nfes.contains(*k) && !scan.nfe_to_ctes.get(*k).is_some_and(|(c, _)| *c)
        })
        .cloned()
        .collect();

    let mut cte_adj: HashMap<&String, Vec<&String>> = HashMap::new();
    for ch in &valid_ctes {
        if let Some((_, c_refs, _)) = scan.ctes.get(ch) {
            let neighbors: Vec<&String> =
                c_refs.iter().filter(|r| valid_ctes.contains(*r)).collect();
            if !neighbors.is_empty() {
                cte_adj.insert(ch, neighbors);
            }
        }
    }

    let comps = CteComponents::from_adj(cte_adj);
    let mut comp_valid_nfes: Vec<BTreeSet<String>> = vec![BTreeSet::new(); comps.components.len()];
    let mut solo_valid_nfes: HashMap<String, BTreeSet<String>> = HashMap::new();

    for ch in &valid_ctes {
        if let Some((_, _, n_refs)) = scan.ctes.get(ch) {
            for n in n_refs {
                if valid_nfes.contains(n) {
                    if let Some(&comp_id) = comps.cte_to_comp.get(ch) {
                        comp_valid_nfes[comp_id].insert(n.clone());
                    } else {
                        solo_valid_nfes
                            .entry(ch.clone())
                            .or_default()
                            .insert(n.clone());
                    }
                }
            }
        }
    }

    for (n, (_, c_refs)) in &scan.nfe_to_ctes {
        if valid_nfes.contains(n) {
            for ch in c_refs {
                if valid_ctes.contains(ch) {
                    if let Some(&comp_id) = comps.cte_to_comp.get(ch) {
                        comp_valid_nfes[comp_id].insert(n.clone());
                    } else {
                        solo_valid_nfes
                            .entry(ch.clone())
                            .or_default()
                            .insert(n.clone());
                    }
                }
            }
        }
    }

    let mut grafo = CteAuditGraph::with_capacity(scan.ctes.len());
    for (ch, (_, c_refs, n_refs)) in scan.ctes {
        let is_valid = valid_ctes.contains(&ch);
        let (expected_ctes, expected_nfes) = if is_valid {
            if let Some(&comp_id) = comps.cte_to_comp.get(&ch) {
                let mut ce: BTreeSet<String> = comps.components[comp_id].iter().cloned().collect();
                ce.extend(c_refs.iter().cloned());
                ce.remove(&ch);
                let mut ne = n_refs.clone();
                ne.extend(comp_valid_nfes[comp_id].iter().cloned());
                (ce, ne)
            } else {
                let mut ce = c_refs.clone();
                ce.remove(&ch);
                let mut ne = n_refs.clone();
                if let Some(extra) = solo_valid_nfes.get(&ch) {
                    ne.extend(extra.iter().cloned());
                }
                (ce, ne)
            }
        } else {
            let mut ce = c_refs.clone();
            ce.remove(&ch);
            (ce, n_refs.clone())
        };

        grafo.insert(
            ch,
            CteAuditGraphEntry {
                valid: is_valid,
                direct_ctes: c_refs,
                direct_nfes: n_refs,
                expected_ctes,
                expected_nfes,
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
