//! Benchmark das estratégias reais de deduplicação (`UniqueIdentification`) sobre
//! `InfoNfe` de produção — sem tipos locais e sem mutar a entrada.
//!
//! Correção do bench anterior: o `get_unique_v1` local usava `Vec::retain`, deduplicando
//! o dataset na primeira iteração; as demais mediam um vetor menor, invalidando a
//! comparação. Aqui todas as arms recebem `&[InfoNfe]` imutável.
//!
//! Atenção à semântica: `get_unique_id` (BTreeMap) mantém a ÚLTIMA ocorrência e ordena
//! por id; `get_unique_v1`/`get_unique_v2` mantêm a PRIMEIRA e preservam a ordem original.
//!
//! Tempo e amostragem são controlados pela CLI (não fixados no código):
//!   cargo bench --bench uniques -- --measurement-time 20 --warm-up-time 5
//! cargo bench --bench uniques
//! xdg-open target/criterion/report/index.html

use criterion::{Criterion, criterion_group, criterion_main};
use read_xml::{UniqueIdentification, nfe::InfoNfe};
use std::hint::black_box;

/// Chave de acesso fictícia de 44 dígitos (modelo 55). Nenhum dado real.
fn chave_ficticia(n: u32) -> String {
    format!("3524010000000000010055{n:022}")
}

fn item(chave: &str, n_item: u32) -> InfoNfe {
    InfoNfe {
        nfe: Some(chave.to_string()),
        n_item: Some(n_item),
        numero_de_itens: 2,
        doc_tipo: "NFe".to_string(),
        emitente_cnpj: Some("00.000.000/0001-00".to_string()),
        emitente_nome: Some("EMPRESA FICTICIA LTDA".to_string()),
        descricao: Some("PRODUTO FICTICIO".to_string()),
        ncm: Some("84713019".to_string()),
        v_prod: Some(100.0),
        ..Default::default()
    }
}

/// 4.000 notas x 2 itens = 8.000 linhas, todas com id único.
fn notas_unicas() -> Vec<InfoNfe> {
    let mut linhas = Vec::with_capacity(8_000);
    for doc in 0..4_000u32 {
        let chave = chave_ficticia(doc);
        for n_item in 1..=2u32 {
            linhas.push(item(&chave, n_item));
        }
    }
    linhas
}

/// 8.000 linhas únicas + 2.000 duplicatas exatas (mesma chave e mesmo item).
fn notas_com_duplicatas() -> Vec<InfoNfe> {
    let mut linhas = notas_unicas();
    for doc in 0..2_000u32 {
        linhas.push(item(&chave_ficticia(doc), 1));
    }
    linhas
}

fn benchmark_get_unique(c: &mut Criterion) {
    let com_duplicatas = notas_com_duplicatas();
    let ja_unico = notas_unicas();

    let mut grupo = c.benchmark_group("get_unique (InfoNfe de producao)");

    // Entrada imutável: toda iteração mede exatamente o mesmo dataset.
    grupo.bench_function("com_duplicatas/get_unique_id (BTreeMap, producao)", |b| {
        b.iter(|| black_box(com_duplicatas.get_unique_id()))
    });
    grupo.bench_function("com_duplicatas/get_unique_v1 (HashSet)", |b| {
        b.iter(|| black_box(com_duplicatas.get_unique_v1()))
    });
    grupo.bench_function("com_duplicatas/get_unique_v2 (Cow)", |b| {
        b.iter(|| black_box(com_duplicatas.get_unique_v2()))
    });

    grupo.bench_function("ja_unico/get_unique_id (BTreeMap, producao)", |b| {
        b.iter(|| black_box(ja_unico.get_unique_id()))
    });
    grupo.bench_function("ja_unico/get_unique_v1 (HashSet)", |b| {
        b.iter(|| black_box(ja_unico.get_unique_v1()))
    });
    grupo.bench_function("ja_unico/get_unique_v2 (Cow, zero clone)", |b| {
        b.iter(|| black_box(ja_unico.get_unique_v2()))
    });

    grupo.finish();
}

criterion_group!(benches, benchmark_get_unique);
criterion_main!(benches);
