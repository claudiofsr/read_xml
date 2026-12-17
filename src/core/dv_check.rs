//! # Verificacao Nao Destrutiva de Digitos Verificadores (DV)
//!
//! Valida em pilha (`zero-allocation`) os digitos verificadores de chaves de acesso
//! ([`Chave`]), CNPJs ([`Cnpj`]) e CPFs ([`Cpf`]) nos documentos fiscais extraidos,
//! emitindo diagnostico em `stderr` sem descartar ou alterar dados do XML.

use rayon::prelude::*;
use std::collections::BTreeSet;

use crate::{
    Arguments, Chave, Cnpj, ColecaoFiscal, Cpf,
    xml_structs::{cte::InfoCte, efinanceira::InfoEFinanceira, nfe::InfoNfe},
};

const MAX_AMOSTRAS_PADRAO: usize = 10;
const MAX_AMOSTRAS_VERBOSE: usize = 100;

/// Configuracao de quais verificacoes de Digito Verificador estao ativas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DvConfig {
    pub chaves: bool,
    pub cnpjs: bool,
    pub cpfs: bool,
}

impl Default for DvConfig {
    fn default() -> Self {
        Self::all()
    }
}

impl DvConfig {
    #[inline]
    pub const fn all() -> Self {
        Self {
            chaves: true,
            cnpjs: true,
            cpfs: true,
        }
    }

    #[inline]
    pub const fn none() -> Self {
        Self {
            chaves: false,
            cnpjs: false,
            cpfs: false,
        }
    }

    #[inline]
    pub const fn from_args(args: &Arguments) -> Self {
        if args.sem_dv {
            Self::none()
        } else {
            Self {
                chaves: args.dv_chaves,
                cnpjs: args.dv_cnpjs,
                cpfs: args.dv_cpfs,
            }
        }
    }

    #[inline]
    pub const fn any(self) -> bool {
        self.chaves || self.cnpjs || self.cpfs
    }
}

/// Consolidado de verificacoes de DV sobre documentos fiscais.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DvReport {
    pub chaves_proprias_verificadas: usize,
    pub chaves_proprias_invalidas: usize,
    pub chaves_ref_verificadas: usize,
    pub chaves_ref_invalidas: usize,
    pub cnpjs_verificados: usize,
    pub cnpjs_invalidos: usize,
    pub cpfs_verificados: usize,
    pub cpfs_invalidos: usize,
    pub amostras_chaves: BTreeSet<String>,
    pub amostras_cnpjs: BTreeSet<String>,
    pub amostras_cpfs: BTreeSet<String>,
}

#[inline]
fn cap_for(verbose: bool) -> usize {
    if verbose {
        MAX_AMOSTRAS_VERBOSE
    } else {
        MAX_AMOSTRAS_PADRAO
    }
}

#[inline]
fn push_sample(set: &mut BTreeSet<String>, cap: usize, ctx: &str, raw: &str) {
    if set.len() < cap {
        set.insert(format!("{ctx}: {raw}"));
    }
}

impl DvReport {
    /// Indica se houve qualquer DV invalido detectado.
    #[inline]
    pub const fn has_invalid(&self) -> bool {
        self.chaves_proprias_invalidas > 0
            || self.chaves_ref_invalidas > 0
            || self.cnpjs_invalidos > 0
            || self.cpfs_invalidos > 0
    }

    /// Mescla outro relatorio neste, respeitando o limite de amostras em RAM.
    pub fn merge(&mut self, other: Self, cap: usize) {
        self.chaves_proprias_verificadas += other.chaves_proprias_verificadas;
        self.chaves_proprias_invalidas += other.chaves_proprias_invalidas;
        self.chaves_ref_verificadas += other.chaves_ref_verificadas;
        self.chaves_ref_invalidas += other.chaves_ref_invalidas;
        self.cnpjs_verificados += other.cnpjs_verificados;
        self.cnpjs_invalidos += other.cnpjs_invalidos;
        self.cpfs_verificados += other.cpfs_verificados;
        self.cpfs_invalidos += other.cpfs_invalidos;

        for s in other.amostras_chaves {
            if self.amostras_chaves.len() >= cap {
                break;
            }
            self.amostras_chaves.insert(s);
        }
        for s in other.amostras_cnpjs {
            if self.amostras_cnpjs.len() >= cap {
                break;
            }
            self.amostras_cnpjs.insert(s);
        }
        for s in other.amostras_cpfs {
            if self.amostras_cpfs.len() >= cap {
                break;
            }
            self.amostras_cpfs.insert(s);
        }
    }

    pub fn check_chave(&mut self, raw: &str, propria: bool, ctx: &str, cap: usize) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        if propria {
            self.chaves_proprias_verificadas += 1;
        } else {
            self.chaves_ref_verificadas += 1;
        }
        let valido = Chave::from_raw(trimmed).is_some_and(|c| c.dv_valido());
        if !valido {
            if propria {
                self.chaves_proprias_invalidas += 1;
            } else {
                self.chaves_ref_invalidas += 1;
            }
            push_sample(&mut self.amostras_chaves, cap, ctx, trimmed);
        }
    }

    pub fn check_cnpj(&mut self, raw: &str, ctx: &str, cap: usize) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        self.cnpjs_verificados += 1;
        let valido = Cnpj::new(trimmed).is_some_and(|c| c.dv_valido());
        if !valido {
            self.cnpjs_invalidos += 1;
            push_sample(&mut self.amostras_cnpjs, cap, ctx, trimmed);
        }
    }

    pub fn check_cpf(&mut self, raw: &str, ctx: &str, cap: usize) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        self.cpfs_verificados += 1;
        let valido = Cpf::new(trimmed).is_some_and(|c| c.dv_valido());
        if !valido {
            self.cpfs_invalidos += 1;
            push_sample(&mut self.amostras_cpfs, cap, ctx, trimmed);
        }
    }

    pub fn check_cte(&mut self, cte: &InfoCte, cfg: DvConfig, cap: usize) {
        if !cfg.any() {
            return;
        }
        if cfg.chaves {
            if let Some(ch) = cte.cte.as_deref() {
                self.check_chave(ch, true, &cte.doc_tipo, cap);
            }
            for ref_key in [
                &cte.remetente_nfes,
                &cte.cte_complementar,
                &cte.cte_anteriores,
                &cte.nfes_vinculados,
            ]
            .into_iter()
            .flatten()
            {
                self.check_chave(ref_key, false, "CTe ref", cap);
            }
        }
        if cfg.cnpjs {
            for (ctx, opt) in [
                ("CTe emitente", &cte.emitente_cnpj),
                ("CTe remetente", &cte.remetente_cnpj),
                ("CTe destinatario", &cte.destinatario_cnpj),
                ("CTe expedidor", &cte.expedidor_cnpj),
                ("CTe recebedor", &cte.recebedor_cnpj),
                ("CTe tomador", &cte.tomador_cnpj),
            ] {
                if let Some(val) = opt.as_deref() {
                    self.check_cnpj(val, ctx, cap);
                }
            }
        }
        if cfg.cpfs {
            for (ctx, opt) in [
                ("CTe emitente", &cte.emitente_cpf),
                ("CTe remetente", &cte.remetente_cpf),
                ("CTe destinatario", &cte.destinatario_cpf),
                ("CTe expedidor", &cte.expedidor_cpf),
                ("CTe recebedor", &cte.recebedor_cpf),
                ("CTe tomador", &cte.tomador_cpf),
            ] {
                if let Some(val) = opt.as_deref() {
                    self.check_cpf(val, ctx, cap);
                }
            }
        }
    }

    pub fn check_nfe_doc(&mut self, first: &InfoNfe, cfg: DvConfig, cap: usize) {
        if !cfg.any() {
            return;
        }
        if cfg.chaves {
            if let Some(ch) = first.nfe.as_deref() {
                self.check_chave(ch, true, "NFe", cap);
            }
            for ref_key in first.ctes.iter().chain(&first.nfes_relacionadas) {
                self.check_chave(ref_key, false, "NFe ref", cap);
            }
        }
        if cfg.cnpjs {
            for (ctx, opt) in [
                ("NFe emitente", &first.emitente_cnpj),
                ("NFe destinatario", &first.destinatario_cnpj),
            ] {
                if let Some(val) = opt.as_deref() {
                    self.check_cnpj(val, ctx, cap);
                }
            }
        }
        if cfg.cpfs {
            for (ctx, opt) in [
                ("NFe emitente", &first.emitente_cpf),
                ("NFe destinatario", &first.destinatario_cpf),
            ] {
                if let Some(val) = opt.as_deref() {
                    self.check_cpf(val, ctx, cap);
                }
            }
        }
    }

    pub fn check_efin(&mut self, ef: &InfoEFinanceira, cfg: DvConfig, cap: usize) {
        if cfg.cnpjs
            && let Some(cnpj) = ef.cnpj_do_declarante.as_deref()
        {
            self.check_cnpj(cnpj, "eFin declarante", cap);
        }
        if let Some(ni) = ef.ni_do_declarado.as_deref() {
            if cfg.cnpjs && ni.contains('/') {
                self.check_cnpj(ni, "eFin declarado", cap);
            } else if cfg.cpfs && ni.contains('-') && !ni.contains('/') {
                self.check_cpf(ni, "eFin declarado", cap);
            }
        }
    }

    /// Emite o balanco da verificacao de DVs no `stderr` (nao interfere com `stdout`).
    pub fn print_report(&self, cfg: DvConfig) {
        if !cfg.any() {
            return;
        }
        if !self.has_invalid() {
            let mut partes = Vec::new();
            if cfg.chaves {
                partes.push(format!(
                    "chaves={}",
                    self.chaves_proprias_verificadas + self.chaves_ref_verificadas
                ));
            }
            if cfg.cnpjs {
                partes.push(format!("cnpjs={}", self.cnpjs_verificados));
            }
            if cfg.cpfs {
                partes.push(format!("cpfs={}", self.cpfs_verificados));
            }
            eprintln!("Digitos Verificadores   : OK ({})", partes.join(", "));
            return;
        }

        eprintln!(
            "\nAviso: Digitos Verificadores (DV) invalidos detectados (dados mantidos fielmente do XML):"
        );
        if cfg.chaves {
            eprintln!(
                "  Chaves proprias       : {} invalida(s) de {} verificada(s)",
                self.chaves_proprias_invalidas, self.chaves_proprias_verificadas
            );
            eprintln!(
                "  Chaves referenciadas  : {} invalida(s) de {} verificada(s)",
                self.chaves_ref_invalidas, self.chaves_ref_verificadas
            );
            for amostra in &self.amostras_chaves {
                eprintln!("    - {amostra}");
            }
        }
        if cfg.cnpjs {
            eprintln!(
                "  CNPJs                 : {} invalido(s) de {} verificado(s)",
                self.cnpjs_invalidos, self.cnpjs_verificados
            );
            for amostra in &self.amostras_cnpjs {
                eprintln!("    - {amostra}");
            }
        }
        if cfg.cpfs {
            eprintln!(
                "  CPFs                  : {} invalido(s) de {} verificado(s)",
                self.cpfs_invalidos, self.cpfs_verificados
            );
            for amostra in &self.amostras_cpfs {
                eprintln!("    - {amostra}");
            }
        }
        eprintln!();
    }
}

/// Verifica DVs em paralelo sobre um slice de CT-es.
pub fn verify_ctes_dv(ctes: &[InfoCte], cfg: DvConfig, verbose: bool) -> DvReport {
    if !cfg.any() || ctes.is_empty() {
        return DvReport::default();
    }
    let cap = cap_for(verbose);
    ctes.par_iter()
        .fold(DvReport::default, |mut acc, cte| {
            acc.check_cte(cte, cfg, cap);
            acc
        })
        .reduce(DvReport::default, |mut a, b| {
            a.merge(b, cap);
            a
        })
}

/// Verifica DVs em paralelo uma unica vez por NF-e (agrupando itens da mesma chave).
pub fn verify_nfes_dv(nfes: &[InfoNfe], cfg: DvConfig, verbose: bool) -> DvReport {
    if !cfg.any() || nfes.is_empty() {
        return DvReport::default();
    }
    let cap = cap_for(verbose);
    let chunks: Vec<&[InfoNfe]> = nfes
        .chunk_by(|a, b| a.nfe.is_some() && a.nfe == b.nfe)
        .collect();
    chunks
        .par_iter()
        .fold(DvReport::default, |mut acc, chunk| {
            if let Some(first) = chunk.first() {
                acc.check_nfe_doc(first, cfg, cap);
            }
            acc
        })
        .reduce(DvReport::default, |mut a, b| {
            a.merge(b, cap);
            a
        })
}

/// Verifica DVs em paralelo sobre um slice de registros e-Financeira.
pub fn verify_efin_dv(efs: &[InfoEFinanceira], cfg: DvConfig, verbose: bool) -> DvReport {
    if !cfg.any() || efs.is_empty() {
        return DvReport::default();
    }
    let cap = cap_for(verbose);
    efs.par_iter()
        .fold(DvReport::default, |mut acc, ef| {
            acc.check_efin(ef, cfg, cap);
            acc
        })
        .reduce(DvReport::default, |mut a, b| {
            a.merge(b, cap);
            a
        })
}

/// Verifica DVs de toda a [`ColecaoFiscal`] em paralelo (motor em memoria).
pub fn verify_colecao_fiscal_dv(docs: &ColecaoFiscal, cfg: DvConfig, verbose: bool) -> DvReport {
    if !cfg.any() {
        return DvReport::default();
    }
    let cap = cap_for(verbose);
    let ((r_cte, r_nfe), r_efin) = rayon::join(
        || {
            rayon::join(
                || verify_ctes_dv(&docs.ctes, cfg, verbose),
                || verify_nfes_dv(&docs.nfes, cfg, verbose),
            )
        },
        || verify_efin_dv(&docs.efinanceiras, cfg, verbose),
    );
    let mut out = r_cte;
    out.merge(r_nfe, cap);
    out.merge(r_efin, cap);
    out
}

#[cfg(test)]
mod tests_dv_check {
    use super::*;
    use crate::calcular_dv;
    use clap::Parser;

    fn chave_valida(modelo: &str, cnpj14: &str, n: u32) -> String {
        let corpo = format!("352601{cnpj14}{modelo}{n:021}");
        let dv = calcular_dv(&corpo).unwrap();
        format!("{corpo}{dv}")
    }

    #[test]
    fn dv_config_respeita_sem_dv_e_flags_individuais() {
        let def = Arguments::try_parse_from(["read-xml"]).unwrap();
        assert_eq!(DvConfig::from_args(&def), DvConfig::all());

        let partial =
            Arguments::try_parse_from(["read-xml", "--dv-chaves=false", "--dv-cpfs=false"])
                .unwrap();
        assert_eq!(
            DvConfig::from_args(&partial),
            DvConfig {
                chaves: false,
                cnpjs: true,
                cpfs: false,
            }
        );

        let none = Arguments::try_parse_from(["read-xml", "--sem-dv"]).unwrap();
        assert_eq!(DvConfig::from_args(&none), DvConfig::none());
        assert!(!DvConfig::from_args(&none).any());
    }

    #[test]
    fn verifica_nfe_uma_vez_por_nota_e_valida_chaves_cnpjs_cpfs() {
        let ch_ok = chave_valida("55", "11222333000181", 1);
        let ultimo = if ch_ok.ends_with('0') { '1' } else { '0' };
        let ch_bad = format!("{}{ultimo}", &ch_ok[..43]);

        let itens = vec![
            InfoNfe {
                nfe: Some(ch_ok.clone()),
                n_item: Some(1),
                emitente_cnpj: Some("11.222.333/0001-81".to_string()),
                destinatario_cpf: Some("123.456.789-09".to_string()),
                ..Default::default()
            },
            InfoNfe {
                nfe: Some(ch_ok),
                n_item: Some(2),
                emitente_cnpj: Some("11.222.333/0001-81".to_string()),
                destinatario_cpf: Some("123.456.789-09".to_string()),
                ..Default::default()
            },
            InfoNfe {
                nfe: Some(ch_bad),
                n_item: Some(1),
                emitente_cnpj: Some("11.222.333/0001-80".to_string()),
                destinatario_cpf: Some("123.456.789-00".to_string()),
                ..Default::default()
            },
        ];

        let rep = verify_nfes_dv(&itens, DvConfig::all(), false);
        assert_eq!(rep.chaves_proprias_verificadas, 2);
        assert_eq!(rep.chaves_proprias_invalidas, 1);
        assert_eq!(rep.cnpjs_verificados, 2);
        assert_eq!(rep.cnpjs_invalidos, 1);
        assert_eq!(rep.cpfs_verificados, 2);
        assert_eq!(rep.cpfs_invalidos, 1);
        assert!(rep.has_invalid());
    }

    #[test]
    fn efin_nao_acusa_nif_estrangeiro_como_cpf_ou_cnpj() {
        let efs = vec![
            InfoEFinanceira {
                cnpj_do_declarante: Some("11.222.333/0001-81".to_string()),
                ni_do_declarado: Some("US123456789".to_string()),
                ..Default::default()
            },
            InfoEFinanceira {
                cnpj_do_declarante: Some("12.ABC.345/0001-88".to_string()),
                ni_do_declarado: Some("123.456.789-09".to_string()),
                ..Default::default()
            },
        ];
        let rep = verify_efin_dv(&efs, DvConfig::all(), false);
        assert_eq!(rep.cnpjs_verificados, 2);
        assert_eq!(rep.cnpjs_invalidos, 0);
        assert_eq!(rep.cpfs_verificados, 1);
        assert_eq!(rep.cpfs_invalidos, 0);
        assert!(!rep.has_invalid());
    }
}
