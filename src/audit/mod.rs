//! Auditoria independente de documentos fiscais: XML como fonte da verdade.
//!
//! Suporta flags diretas em `read-xml audit` (`-k`, `-c`, `-x`, `-a`, `-g`, `--mostrar-xml`,
//! `--mostrar-xml-completo`, `--primeiro-divergente`, `--inspecionar-xml`, `--salvar-divergencias`,
//! `--resumo-colunas`) e os subcomandos `chave`, `amostra` e `grafo`.

mod compare;
mod dsu;
mod index;

use clap::{CommandFactory, Parser};
use rayon::prelude::*;
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

pub use dsu::{
    CteAuditGraph, CteAuditGraphEntry, construir_grafo_cte_audit, count_nontrivial_audit_components,
};

use crate::{
    Arguments, AuditArgs, AuditCommand, AuditGraphArgs, AuditKeyArgs, AuditOptions,
    AuditSampleArgs, DvConfig, XmlParserError, XmlParserResult, splitmix64,
};
use compare::{
    AuditCtx, CsvData, DocAuditOutcome, auditar_cancelado, auditar_cte, auditar_nfe,
    decode_xml_original, find_item_column, format_xml_indented, group_rows_by_key, limpa, read_csv,
};
use index::{DocIndex, DocKind, doc_kind_from_key, index_sources, normalize_key, valid_key};

pub fn run(audit: &AuditArgs, dv_config: DvConfig) -> XmlParserResult<()> {
    match &audit.command {
        Some(AuditCommand::Chave(args)) => run_chave(args, &audit.options, dv_config),
        Some(AuditCommand::Amostra(args)) => run_amostra(args, &audit.options, dv_config),
        Some(AuditCommand::Grafo(args)) => run_grafo(args, &audit.options, dv_config),
        None => run_direct(&audit.options, dv_config),
    }
}

fn internal_parser_args() -> XmlParserResult<Arguments> {
    Arguments::try_parse_from(["read-xml"]).map_err(|err| {
        XmlParserError::InvalidDocument(format!(
            "nao foi possivel criar argumentos internos: {err}"
        ))
    })
}

fn validate_key_arg(raw: &str) -> XmlParserResult<String> {
    let key = normalize_key(raw);
    if !valid_key(&key) {
        return Err(XmlParserError::InvalidDocument(format!(
            "chave invalida '{raw}': deve ter 44 caracteres no formato oficial"
        )));
    }
    if doc_kind_from_key(&key).is_none() {
        let model = &key[20..22];
        return Err(XmlParserError::InvalidDocument(format!(
            "modelo {model} da chave '{key}' nao suportado pela auditoria"
        )));
    }
    Ok(key)
}

fn deduce_tipo_from_csv(csv_path: &Path, options: &AuditOptions) -> Option<DocKind> {
    if let Some(t) = options.tipo.as_deref() {
        return DocKind::from_filter(t);
    }
    let name = csv_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if name.contains("cte") {
        Some(DocKind::Cte)
    } else if name.contains("nfe") {
        Some(DocKind::Nfe)
    } else {
        None
    }
}

/// Resolve um arquivo CSV ou procura automaticamente `documentos_fiscais-nfes.csv` / `-ctes.csv`
/// no diretorio informado (ou no diretorio atual `.`).
fn resolve_csv_path(
    explicit_csv: Option<&Path>,
    keys: &[String],
    tipo: Option<DocKind>,
) -> XmlParserResult<PathBuf> {
    let candidate = explicit_csv.unwrap_or_else(|| Path::new("."));
    if !candidate.exists() {
        return Err(XmlParserError::PathNotFound {
            path: candidate.to_path_buf(),
        });
    }
    if candidate.is_file() {
        return Ok(candidate.to_path_buf());
    }

    let expected = tipo.or_else(|| keys.first().and_then(|k| doc_kind_from_key(k)));
    let nfe_csv = candidate.join("documentos_fiscais-nfes.csv");
    let cte_csv = candidate.join("documentos_fiscais-ctes.csv");

    let resolved = match expected {
        Some(DocKind::Nfe) => nfe_csv,
        Some(DocKind::Cte) => cte_csv,
        None => {
            if nfe_csv.exists() {
                nfe_csv
            } else {
                cte_csv
            }
        }
    };

    if !resolved.exists() {
        return Err(XmlParserError::InvalidDocument(format!(
            "CSV nao encontrado em '{}' (esperado '{}'); informe --csv ARQUIVO ou -t nfe|cte",
            candidate.display(),
            resolved.display()
        )));
    }
    Ok(resolved)
}

struct SampleParams {
    n: usize,
    seed: u64,
    tipo: Option<DocKind>,
    min_itens: usize,
    porcentagem_top: f64,
}

fn sample_keys_stratified(
    grupos: &HashMap<String, Vec<usize>>,
    csv: &CsvData,
    index: &DocIndex,
    params: &SampleParams,
) -> Vec<String> {
    let SampleParams {
        n,
        seed,
        tipo,
        min_itens,
        porcentagem_top,
    } = *params;

    let item_col = find_item_column(&csv.headers);
    let mut entries: Vec<(String, usize)> = grupos
        .iter()
        .filter_map(|(chave, row_indices)| {
            if chave.len() != 44 || !index.princ.contains_key(chave) {
                return None;
            }
            let kind = doc_kind_from_key(chave)?;
            if let Some(wanted) = tipo
                && kind != wanted
            {
                return None;
            }
            let qtd = row_indices
                .iter()
                .filter(|&&ri| {
                    let v = item_col
                        .and_then(|ci| csv.rows[ri].get(ci))
                        .map(|s| limpa(Some(s)))
                        .unwrap_or("");
                    !v.is_empty() && v != "0"
                })
                .count();
            if min_itens > 0 && kind == DocKind::Nfe && qtd < min_itens {
                return None;
            }
            Some((chave.clone(), qtd))
        })
        .collect();

    let take_n = n.min(entries.len());
    if take_n == 0 {
        return Vec::new();
    }

    if porcentagem_top <= 0.0 || tipo == Some(DocKind::Cte) {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let mut cand: Vec<String> = entries.into_iter().map(|(k, _)| k).collect();
        let mut state = splitmix64(seed);
        for i in 0..take_n {
            state = splitmix64(state.wrapping_add(i as u64));
            let j = i + (state as usize) % (cand.len() - i);
            cand.swap(i, j);
        }
        cand.truncate(take_n);
        return cand;
    }

    entries.sort_by(|a, b| Reverse(a.1).cmp(&Reverse(b.1)).then_with(|| a.0.cmp(&b.0)));
    let top_target = ((take_n as f64) * porcentagem_top / 100.0)
        .round()
        .clamp(0.0, take_n as f64) as usize;

    let mut top_selected = Vec::with_capacity(top_target);
    let mut chosen_set = HashSet::with_capacity(take_n);
    let mut seen_emits = HashSet::with_capacity(top_target);

    for (k, _) in &entries {
        if top_selected.len() >= top_target {
            break;
        }
        let emit = &k[6..20];
        if seen_emits.insert(emit.to_string()) {
            chosen_set.insert(k.clone());
            top_selected.push(k.clone());
        }
    }

    if top_selected.len() < top_target {
        for (k, _) in &entries {
            if top_selected.len() >= top_target {
                break;
            }
            if chosen_set.insert(k.clone()) {
                top_selected.push(k.clone());
            }
        }
    }

    let mut rest: Vec<String> = entries
        .iter()
        .map(|(k, _)| k)
        .filter(|k| !chosen_set.contains(*k))
        .cloned()
        .collect();
    let rand_target = (take_n - top_selected.len()).min(rest.len());
    let mut state = splitmix64(seed);
    for i in 0..rand_target {
        state = splitmix64(state.wrapping_add(i as u64));
        let j = i + (state as usize) % (rest.len() - i);
        rest.swap(i, j);
    }
    rest.truncate(rand_target);

    let count_by_key: HashMap<String, usize> = entries.into_iter().collect();
    let mut selected = top_selected;
    selected.extend(rest);
    selected.sort_by(|a, b| {
        Reverse(count_by_key.get(a).copied().unwrap_or(0))
            .cmp(&Reverse(count_by_key.get(b).copied().unwrap_or(0)))
            .then_with(|| a.cmp(b))
    });
    selected
}

fn build_graph_from_index(index: &DocIndex, parser_args: &Arguments) -> CteAuditGraph {
    let nfe_keys: HashSet<String> = index
        .princ
        .iter()
        .filter(|(_, e)| e.kind == DocKind::Nfe)
        .map(|(k, _)| k.clone())
        .collect();
    construir_grafo_cte_audit(&index.source_paths, &nfe_keys, parser_args)
}

fn maybe_build_graph(
    keys: &[String],
    index: &DocIndex,
    options: &AuditOptions,
    parser_args: &Arguments,
) -> Option<CteAuditGraph> {
    if options.sem_grafo {
        return None;
    }
    let needs_graph = options.grafo
        || keys.iter().any(|k| {
            index.princ.get(k).is_some_and(|e| e.kind == DocKind::Cte)
                || doc_kind_from_key(k) == Some(DocKind::Cte)
        });
    if !needs_graph {
        return None;
    }
    if !options.quiet {
        println!("🕸️  Construindo grafo DSU independente (XMLs dos ZIPs/soltos)...");
    }
    let grafo = build_graph_from_index(index, parser_args);
    if !options.quiet {
        println!("   {} CT-e(s) indexados no grafo.", grafo.len());
    }
    Some(grafo)
}

fn audit_single_key(
    key: &str,
    index: &DocIndex,
    grupos: &HashMap<String, Vec<usize>>,
    grafo: Option<&CteAuditGraph>,
    ctx: &AuditCtx<'_>,
) -> DocAuditOutcome {
    let rows = grupos.get(key).map(Vec::as_slice).unwrap_or(&[]);
    if let Some(entry) = index.princ.get(key) {
        match entry.kind {
            DocKind::Nfe => auditar_nfe(key, entry, rows, ctx),
            DocKind::Cte => auditar_cte(key, entry, rows, grafo, ctx),
        }
    } else if let Some(ev_docs) = index.outros.get(key) {
        auditar_cancelado(key, ev_docs, rows, ctx)
    } else {
        DocAuditOutcome {
            key: key.to_string(),
            divergent: 1,
            divergent_fields: vec!["XML.ausente".to_string()],
            report: Some(format!("❌ {key}: XML nao encontrado nos ZIPs/XMLs.")),
        }
    }
}

fn execute_audit_batch(
    keys: &[String],
    index: &DocIndex,
    grupos: &HashMap<String, Vec<usize>>,
    grafo: Option<&CteAuditGraph>,
    ctx: &AuditCtx<'_>,
) -> XmlParserResult<()> {
    let stop_on_first = ctx.options.fail_fast || ctx.options.primeiro_divergente;
    let mut total_div = 0usize;
    let mut div_keys: Vec<String> = Vec::new();
    let mut col_counts: BTreeMap<String, usize> = BTreeMap::new();

    let mut record = |outcome: DocAuditOutcome| {
        if let Some(report) = outcome.report {
            println!("{report}");
        }
        if outcome.divergent > 0 {
            total_div += outcome.divergent;
            div_keys.push(outcome.key);
            for field in outcome.divergent_fields {
                *col_counts.entry(field).or_default() += 1;
            }
        }
    };

    let audited = if stop_on_first || keys.len() <= 1 {
        let mut count = 0usize;
        for key in keys {
            let outcome = audit_single_key(key, index, grupos, grafo, ctx);
            count += 1;
            let had_div = outcome.divergent > 0;
            record(outcome);
            if stop_on_first && had_div {
                break;
            }
        }
        count
    } else {
        let outcomes: Vec<DocAuditOutcome> = keys
            .par_iter()
            .map(|key| audit_single_key(key, index, grupos, grafo, ctx))
            .collect();
        let count = outcomes.len();
        for outcome in outcomes {
            record(outcome);
        }
        count
    };

    if let Some(out_path) = &ctx.options.salvar_divergencias {
        let mut buf = String::with_capacity(div_keys.len() * 45);
        for k in &div_keys {
            buf.push_str(k);
            buf.push('\n');
        }
        fs::write(out_path, buf)?;
        eprintln!(
            "Chaves divergentes salvas em '{}' ({} chave(s)).",
            out_path.display(),
            div_keys.len()
        );
    }

    if ctx.options.resumo_colunas && !col_counts.is_empty() {
        let mut sorted: Vec<(String, usize)> = col_counts.into_iter().collect();
        sorted.sort_by(|a, b| Reverse(a.1).cmp(&Reverse(b.1)).then_with(|| a.0.cmp(&b.0)));
        println!("\nResumo por coluna divergente:");
        for (col, qtd) in sorted {
            println!("  {qtd:>5}x  {col}");
        }
    }

    if keys.len() > 1 || ctx.options.quiet {
        println!(
            "\n{}\nResumo: {} auditadas, {} com divergencia.",
            "#".repeat(80),
            audited,
            total_div
        );
    }

    if total_div > 0 {
        return Err(XmlParserError::InvalidDocument(format!(
            "auditoria encontrou divergencias em {total_div} documento(s)"
        )));
    }
    Ok(())
}

fn run_inspect_xml(keys: &[String], options: &AuditOptions) -> XmlParserResult<()> {
    if keys.is_empty() {
        return Err(XmlParserError::InvalidDocument(
            "informe ao menos uma chave com -k / posicional para --inspecionar-xml".into(),
        ));
    }
    let parser_args = internal_parser_args()?;
    if !options.quiet {
        println!("🔎 Indexando ZIPs/XMLs...");
    }
    let index = index_sources(options, &parser_args)?;

    let mut missing = 0usize;
    for key in keys {
        if let Some(entry) = index.princ.get(key) {
            let bytes = entry.read_bytes()?;
            println!(
                "\n{}\n{} {key}\nXML: {}\n{}",
                "=".repeat(80),
                entry.kind.as_upper_str(),
                entry.display_location(true),
                "=".repeat(80)
            );
            println!(
                "{}",
                format_xml_indented(&decode_xml_original(&bytes)).trim_end()
            );
        } else if let Some(ev_docs) = index.outros.get(key) {
            for doc in ev_docs {
                let bytes = doc.read_bytes()?;
                println!(
                    "\n{}\nEVENTO/{} {key}\nXML: {}\n{}",
                    "=".repeat(80),
                    doc.kind.as_upper_str(),
                    doc.display_location(true),
                    "=".repeat(80)
                );
                println!(
                    "{}",
                    format_xml_indented(&decode_xml_original(&bytes)).trim_end()
                );
            }
        } else {
            eprintln!("❌ {key}: XML nao encontrado nas fontes informadas.");
            missing += 1;
        }
    }

    if missing > 0 {
        return Err(XmlParserError::InvalidDocument(format!(
            "{missing} chave(s) nao encontrada(s)"
        )));
    }
    Ok(())
}

/// Parseia argumentos posicionais de `audit chave`: aceita `CHAVE CSV`, `CHAVE... CSV`
/// ou pares `csv DIR` / `xml DIR`.
fn parse_chave_tokens(
    raw_args: &[String],
    base_opts: &AuditOptions,
) -> XmlParserResult<(Vec<String>, AuditOptions)> {
    let mut opts = base_opts.clone();
    let mut keys: Vec<String> = Vec::new();
    for rk in &base_opts.keys {
        keys.push(validate_key_arg(rk)?);
    }

    let mut positional_other: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < raw_args.len() {
        let tok = &raw_args[i];
        if tok.eq_ignore_ascii_case("csv") && i + 1 < raw_args.len() {
            opts.csv_path = Some(PathBuf::from(&raw_args[i + 1]));
            i += 2;
        } else if tok.eq_ignore_ascii_case("xml") && i + 1 < raw_args.len() {
            opts.xml.push(PathBuf::from(&raw_args[i + 1]));
            i += 2;
        } else {
            let norm = normalize_key(tok);
            if valid_key(&norm) {
                keys.push(validate_key_arg(tok)?);
            } else {
                positional_other.push(tok.clone());
            }
            i += 1;
        }
    }

    if !positional_other.is_empty() {
        if positional_other.len() == 1 && opts.csv_path.is_none() {
            opts.csv_path = Some(PathBuf::from(&positional_other[0]));
        } else {
            return Err(XmlParserError::InvalidDocument(format!(
                "argumentos nao reconhecidos em `audit chave`: {:?}",
                positional_other
            )));
        }
    }

    Ok((keys, opts))
}

fn run_chave(
    args: &AuditKeyArgs,
    base_opts: &AuditOptions,
    dv_config: DvConfig,
) -> XmlParserResult<()> {
    let (keys, opts) = parse_chave_tokens(&args.args, base_opts)?;
    if opts.inspecionar_xml {
        return run_inspect_xml(&keys, &opts);
    }
    if keys.is_empty() {
        return Err(XmlParserError::InvalidDocument(
            "informe ao menos uma chave (posicional ou via -k/--key)".into(),
        ));
    }

    let filter_kind = opts.tipo.as_deref().and_then(DocKind::from_filter);
    for key in &keys {
        if let Some(expected) = filter_kind
            && doc_kind_from_key(key) != Some(expected)
        {
            return Err(XmlParserError::InvalidDocument(format!(
                "a chave '{key}' nao corresponde a --tipo={}",
                opts.tipo.as_deref().unwrap_or_default()
            )));
        }
    }

    let csv_path = resolve_csv_path(opts.csv_path.as_deref(), &keys, filter_kind)?;
    let parser_args = internal_parser_args()?;
    let csv = read_csv(&csv_path)?;
    let grupos = group_rows_by_key(&csv)?;
    if !opts.quiet {
        println!("🔎 Indexando ZIPs/XMLs...");
    }
    let index = index_sources(&opts, &parser_args)?;
    let grafo = maybe_build_graph(&keys, &index, &opts, &parser_args);

    let ctx = AuditCtx {
        csv: &csv,
        options: &opts,
        parser_args: &parser_args,
        dv_config,
    };
    execute_audit_batch(&keys, &index, &grupos, grafo.as_ref(), &ctx)
}

fn run_amostra(
    args: &AuditSampleArgs,
    base_opts: &AuditOptions,
    dv_config: DvConfig,
) -> XmlParserResult<()> {
    let n = base_opts.amostra.ok_or_else(|| {
        XmlParserError::InvalidDocument("informe a quantidade com -a / -n <N>".into())
    })?;
    if n == 0 {
        return Err(XmlParserError::InvalidDocument(
            "a quantidade -a/-n deve ser maior que zero".into(),
        ));
    }
    let pct = base_opts.porcentagem_val();
    if !(0.0..=100.0).contains(&pct) {
        return Err(XmlParserError::InvalidDocument(
            "--porcentagem deve estar entre 0 e 100".into(),
        ));
    }

    let filter_kind = base_opts.tipo.as_deref().and_then(DocKind::from_filter);
    let csv_hint = args.csv.as_deref().or(base_opts.csv_path.as_deref());
    let csv_path = resolve_csv_path(csv_hint, &[], filter_kind)?;

    let parser_args = internal_parser_args()?;
    let csv = read_csv(&csv_path)?;
    let grupos = group_rows_by_key(&csv)?;
    if !base_opts.quiet {
        println!("🔎 Indexando ZIPs/XMLs...");
    }
    let index = index_sources(base_opts, &parser_args)?;

    let tipo = deduce_tipo_from_csv(&csv_path, base_opts);
    let keys = sample_keys_stratified(
        &grupos,
        &csv,
        &index,
        &SampleParams {
            n,
            seed: base_opts.seed_val(),
            tipo,
            min_itens: base_opts.min_itens_val(),
            porcentagem_top: pct,
        },
    );
    if !base_opts.quiet {
        println!(
            "🎲 {} chave(s) (seed={}, tipo={}, min_itens={}, top={}%)",
            keys.len(),
            base_opts.seed_val(),
            tipo.map_or("todos", |t| match t {
                DocKind::Nfe => "nfe",
                DocKind::Cte => "cte",
            }),
            base_opts.min_itens_val(),
            pct
        );
    }

    let grafo = maybe_build_graph(&keys, &index, base_opts, &parser_args);
    let ctx = AuditCtx {
        csv: &csv,
        options: base_opts,
        parser_args: &parser_args,
        dv_config,
    };
    execute_audit_batch(&keys, &index, &grupos, grafo.as_ref(), &ctx)
}

fn run_grafo(
    args: &AuditGraphArgs,
    base_opts: &AuditOptions,
    dv_config: DvConfig,
) -> XmlParserResult<()> {
    let (mut keys, opts) = parse_chave_tokens(&args.args, base_opts)?;
    for k in &keys {
        if doc_kind_from_key(k) != Some(DocKind::Cte) {
            return Err(XmlParserError::InvalidDocument(format!(
                "audit grafo espera chaves de CT-e, mas '{k}' nao e CT-e"
            )));
        }
    }

    let csv_path = resolve_csv_path(opts.csv_path.as_deref(), &keys, Some(DocKind::Cte))?;
    let parser_args = internal_parser_args()?;
    let csv = read_csv(&csv_path)?;
    let grupos = group_rows_by_key(&csv)?;
    if !opts.quiet {
        println!("🔎 Indexando ZIPs/XMLs...");
    }
    let index = index_sources(&opts, &parser_args)?;

    if !opts.quiet {
        println!("🕸️  Construindo grafo DSU independente (XMLs dos ZIPs/soltos)...");
    }
    let grafo = build_graph_from_index(&index, &parser_args);
    let n_comp = count_nontrivial_audit_components(&grafo);
    if !opts.quiet {
        println!(
            "   {} CT-e(s) indexados no grafo ({} componente(s) transitiva(s) com >= 2 CT-es).",
            grafo.len(),
            n_comp
        );
    }

    if keys.is_empty() {
        if let Some(n) = opts.amostra {
            if n == 0 {
                return Err(XmlParserError::InvalidDocument(
                    "a quantidade -a/-n deve ser maior que zero".into(),
                ));
            }
            keys = sample_keys_stratified(
                &grupos,
                &csv,
                &index,
                &SampleParams {
                    n,
                    seed: opts.seed_val(),
                    tipo: Some(DocKind::Cte),
                    min_itens: 0,
                    porcentagem_top: 0.0,
                },
            );
            if !opts.quiet {
                println!(
                    "🎲 {} CT-e(s) sorteados (seed={})",
                    keys.len(),
                    opts.seed_val()
                );
            }
        } else {
            let mut all_ctes: Vec<String> = grupos
                .keys()
                .filter(|k| {
                    k.len() == 44
                        && doc_kind_from_key(k) == Some(DocKind::Cte)
                        && (index.princ.contains_key(*k) || index.outros.contains_key(*k))
                })
                .cloned()
                .collect();
            all_ctes.sort();
            keys = all_ctes;
        }
    }

    if keys.is_empty() {
        println!("Aviso: nenhum CT-e correspondente encontrado para auditar no grafo.");
        return Ok(());
    }

    let graph_opt = (!opts.sem_grafo).then_some(&grafo);
    let ctx = AuditCtx {
        csv: &csv,
        options: &opts,
        parser_args: &parser_args,
        dv_config,
    };
    execute_audit_batch(&keys, &index, &grupos, graph_opt, &ctx)
}

fn run_direct(options: &AuditOptions, dv_config: DvConfig) -> XmlParserResult<()> {
    if options.inspecionar_xml {
        let mut keys = Vec::with_capacity(options.keys.len());
        for rk in &options.keys {
            keys.push(validate_key_arg(rk)?);
        }
        return run_inspect_xml(&keys, options);
    }
    if !options.keys.is_empty() {
        return run_chave(&AuditKeyArgs::default(), options, dv_config);
    }
    if options.grafo {
        return run_grafo(&AuditGraphArgs::default(), options, dv_config);
    }
    if options.amostra.is_some() {
        return run_amostra(&AuditSampleArgs::default(), options, dv_config);
    }
    let mut root_cmd = Arguments::command();
    if let Some(sub) = root_cmd.find_subcommand_mut("audit") {
        let _ = sub.print_help();
    }
    println!();
    Err(XmlParserError::InvalidDocument(
        "informe -k/--key, -a/--amostra, -g/--grafo ou um subcomando (chave, amostra, grafo)"
            .into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_keys_is_deterministic_with_same_seed_and_stratified() {
        let mut index = DocIndex::default();
        let mut grupos = HashMap::new();
        let mut rows = Vec::new();

        for i in 1..=20u32 {
            let key = format!("35240611111111000191550010000000{i:02}10000000{i:02}");
            index.princ.insert(
                key.clone(),
                index::DocEntry {
                    kind: DocKind::Nfe,
                    source: index::XmlSource::LooseFile(PathBuf::from(format!("{key}.xml"))),
                },
            );
            let mut r_indices = Vec::new();
            let items_count = if i % 2 == 0 { i as usize } else { 1 };
            for item_idx in 1..=items_count {
                let row_idx = rows.len();
                rows.push(csv::StringRecord::from(vec![
                    key.as_str(),
                    &item_idx.to_string(),
                ]));
                r_indices.push(row_idx);
            }
            grupos.insert(key, r_indices);
        }

        let csv = CsvData {
            headers: csv::StringRecord::from(vec![
                "Chave da Nota Fiscal Eletrônica : NF Item (Todos)",
                "Número do Item : NF Item (Todos)",
            ]),
            rows,
        };

        let s1 = sample_keys_stratified(
            &grupos,
            &csv,
            &index,
            &SampleParams {
                n: 5,
                seed: 1973,
                tipo: Some(DocKind::Nfe),
                min_itens: 3,
                porcentagem_top: 0.0,
            },
        );
        let s2 = sample_keys_stratified(
            &grupos,
            &csv,
            &index,
            &SampleParams {
                n: 5,
                seed: 1973,
                tipo: Some(DocKind::Nfe),
                min_itens: 3,
                porcentagem_top: 0.0,
            },
        );
        assert_eq!(s1.len(), 5);
        assert_eq!(s1, s2);

        let s_top = sample_keys_stratified(
            &grupos,
            &csv,
            &index,
            &SampleParams {
                n: 5,
                seed: 1973,
                tipo: Some(DocKind::Nfe),
                min_itens: 2,
                porcentagem_top: 40.0,
            },
        );
        assert_eq!(s_top.len(), 5);
        assert_eq!(grupos[&s_top[0]].len(), 20);
        assert_eq!(grupos[&s_top[1]].len(), 18);
    }
}
