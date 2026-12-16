//! Regressão completa do Valor da Nota Proporcional (Mandamentos 02/03/07/09):
//! cobre casos banais, todos os casos extremos (ausência vs `<vProd/>` vs `0.00`,
//! ausência de `vNF`, item único sem `vNF`, rateio `> 0.02`, tolerância `<= 0.02`,
//! lote de 1.000 itens), adulterações detectadas pelo `read-xml audit` e paridade
//! estrita `-catr` vs `-catrb`. Dados estritamente fictícios.
use read_xml::{
    nfe::InfoNfe, nfe_chunk_proportional_values, nfe_item_tem_valor, nfe_item_vb01_base,
    nfes_to_receita,
};
use std::fs;
use std::process::Command;

const CHAVE: &str = "Chave da Nota Fiscal Eletrônica : NF Item (Todos)";
const ITEM: &str = "Número do Item : NF Item (Todos)";
const TOT: &str = "Valor Total : NF (Todos) SOMA";
const PROP: &str = "Valor da Nota Proporcional : NF Item (Todos) SOMA";

const K_A: &str = "35260111111111000191550010000000101000000101";
const K_B: &str = "35260111111111000191550010000000201000000202";
const K_C: &str = "35260111111111000191550010000000301000000303";
const K_D: &str = "35260111111111000191550010000000401000000404";
const K_E: &str = "35260111111111000191550010000000501000000505";
const K_F: &str = "35260111111111000191550010000000601000000606";
const K_G: &str = "35260111111111000191550010000000701000000707";
const K_H: &str = "35260111111111000191550010000000801000000808";
const K_I: &str = "35260111111111000191550010000000901000000909";
const K_J: &str = "35260111111111000191550010000001001000001000";
const K_K: &str = "35260111111111000191550010000001101000001101";

fn det(n: &str, corpo_prod: &str) -> String {
    format!(
        "<det nItem=\"{n}\"><prod><xProd>ITEM FICTICIO {n}</xProd><NCM>84713019</NCM><CFOP>5102</CFOP>{corpo_prod}</prod><imposto><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imposto></det>"
    )
}

fn nfe(chave: &str, dets: &str, v_nf: Option<&str>) -> String {
    let icms_tot = match v_nf {
        Some(v) => format!("<ICMSTot><vNF>{v}</vNF></ICMSTot>"),
        None => "<ICMSTot/>".to_string(),
    };
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
<NFe><infNFe Id="NFe{chave}" versao="4.00">
<ide><nNF>10</nNF><dhEmi>2026-01-10T09:00:00-03:00</dhEmi><tpNF>1</tpNF></ide>
<emit><CNPJ>11111111000191</CNPJ><xNome>EMPRESA MODELO LTDA</xNome><CRT>3</CRT></emit>
{dets}
<total>{icms_tot}</total>
<transp><modFrete>9</modFrete></transp>
</infNFe></NFe>
<protNFe versao="4.00"><infProt><chNFe>{chave}</chNFe><cStat>100</cStat></infProt></protNFe>
</nfeProc>"#
    )
}

fn linhas_csv(path: &std::path::Path) -> Vec<Vec<String>> {
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(b';')
        .from_path(path)
        .unwrap();
    let mut out = vec![
        rdr.headers()
            .unwrap()
            .iter()
            .map(String::from)
            .collect::<Vec<_>>(),
    ];
    for r in rdr.records() {
        out.push(r.unwrap().iter().map(String::from).collect());
    }
    out
}

fn celula(rows: &[Vec<String>], chave: &str, item: &str, col: &str) -> String {
    let h = &rows[0];
    let ic = h.iter().position(|c| c == CHAVE).unwrap();
    let ii = h.iter().position(|c| c == ITEM).unwrap();
    let ix = h.iter().position(|c| c == col).unwrap();
    rows.iter()
        .skip(1)
        .find(|r| r[ic] == chave && r[ii] == item)
        .unwrap()[ix]
        .clone()
}

fn num(s: &str) -> f64 {
    s.parse().unwrap()
}

fn escrever_csv(path: &std::path::Path, rows: &[Vec<String>]) {
    let mut w = csv::WriterBuilder::new()
        .delimiter(b';')
        .from_path(path)
        .unwrap();
    for r in rows {
        w.write_record(r).unwrap();
    }
    w.flush().unwrap();
}

#[test]
fn test_bug1_proporcional_ausente_nao_inventa_e_auditoria_alinhada() {
    let dir_xml = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let work_b = tempfile::tempdir().unwrap();

    let notas = [
        // A: item 1 com vProd; item 2 SEM vProd/vItem, apenas vOutro=8.00.
        (
            K_A,
            format!(
                "{}{}",
                det("1", "<vProd>100.00</vProd>"),
                det("2", "<vOutro>8.00</vOutro>")
            ),
            Some("100.00"),
        ),
        // B: dois itens sem qualquer valor próprio; vNF conhecido.
        (
            K_B,
            format!("{}{}", det("1", ""), det("2", "")),
            Some("100.00"),
        ),
        // C: item único sem vProd; valor legal = vNF (exceção preservada).
        (K_C, det("1", ""), Some("50.00")),
        // D: os 3 estados juntos: vProd=100, tag vazia <vProd/>+vOutro=12, e <vProd>0.00</vProd>.
        (
            K_D,
            format!(
                "{}{}{}",
                det("1", "<vProd>100.00</vProd>"),
                det("2", "<vProd/><vOutro>12.00</vOutro>"),
                det("3", "<vProd>0.00</vProd>")
            ),
            Some("100.00"),
        ),
        // E: multi-item sem vProd/vItem e SEM vNF -> Item 0 e itens 1..2 vazios.
        (K_E, format!("{}{}", det("1", ""), det("2", "")), None),
        // F: multi-item sem vNF, mas com vProd nos itens -> soma dos itens no Item 0.
        (
            K_F,
            format!(
                "{}{}",
                det("1", "<vProd>100.00</vProd>"),
                det("2", "<vProd>50.00</vProd>")
            ),
            None,
        ),
        // G: item único sem vProd e SEM vNF -> vazio.
        (K_G, det("1", ""), None),
        // H: item único com vProd=0.00 e vNF=0.00 -> zero real preservado.
        (K_H, det("1", "<vProd>0.00</vProd>"), Some("0.00")),
        // I: rateio > R$ 0,02 sem contaminação por vFrete em item sem vProd.
        (
            K_I,
            format!(
                "{}{}{}",
                det("1", "<vProd>100.00</vProd>"),
                det("2", "<vProd>50.00</vProd>"),
                det("3", "<vFrete>30.00</vFrete>")
            ),
            Some("120.00"),
        ),
        // J: diferença <= R$ 0,02 preserva valores exatos dos itens sem ratear.
        (
            K_J,
            format!(
                "{}{}",
                det("1", "<vProd>100.00</vProd>"),
                det("2", "<vProd>50.00</vProd>")
            ),
            Some("150.02"),
        ),
        // K: multi-item todo explicitamente zerado (0.00).
        (
            K_K,
            format!(
                "{}{}",
                det("1", "<vProd>0.00</vProd>"),
                det("2", "<vProd>0.00</vProd>")
            ),
            Some("0.00"),
        ),
    ];

    for (k, dets, vnf) in &notas {
        fs::write(
            dir_xml.path().join(format!("{k}_NFe.xml")),
            nfe(k, dets, *vnf),
        )
        .unwrap();
    }

    let bin = env!("CARGO_BIN_EXE_read-xml");
    let out = Command::new(bin)
        .args(["-catr", "-p"])
        .arg(dir_xml.path())
        .current_dir(work.path())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let csv_path = work.path().join("documentos_fiscais-nfes.csv");
    let rows = linhas_csv(&csv_path);

    // A: rateio não contaminado e item ausente VAZIO.
    assert!((num(&celula(&rows, K_A, "1", PROP)) - 100.0).abs() <= read_xml::FLOAT_EPSILON);
    assert_eq!(celula(&rows, K_A, "2", PROP), "");
    assert!((num(&celula(&rows, K_A, "0", TOT)) - 100.0).abs() <= read_xml::FLOAT_EPSILON);
    assert!((num(&celula(&rows, K_A, "0", PROP)) - 0.0).abs() <= read_xml::FLOAT_EPSILON);
    assert!((num(&celula(&rows, K_A, "2", TOT)) - 0.0).abs() <= read_xml::FLOAT_EPSILON);

    // B: vNF não é replicado por item.
    assert_eq!(celula(&rows, K_B, "1", PROP), "");
    assert_eq!(celula(&rows, K_B, "2", PROP), "");
    assert!((num(&celula(&rows, K_B, "0", TOT)) - 100.0).abs() <= read_xml::FLOAT_EPSILON);

    // C: item único com vNF.
    assert!((num(&celula(&rows, K_C, "1", PROP)) - 50.0).abs() <= read_xml::FLOAT_EPSILON);
    assert!((num(&celula(&rows, K_C, "1", TOT)) - 50.0).abs() <= read_xml::FLOAT_EPSILON);

    // D: 3 estados (<vProd/> -> vazio, <vProd>0.00</vProd> -> 0.0 real).
    assert!((num(&celula(&rows, K_D, "1", PROP)) - 100.0).abs() <= read_xml::FLOAT_EPSILON);
    assert_eq!(celula(&rows, K_D, "2", PROP), "");
    assert!((num(&celula(&rows, K_D, "3", PROP)) - 0.0).abs() <= read_xml::FLOAT_EPSILON);

    // E: sem vNF e sem vProd -> vazio em tudo.
    for it in ["0", "1", "2"] {
        assert_eq!(celula(&rows, K_E, it, TOT), "");
        assert_eq!(celula(&rows, K_E, it, PROP), "");
    }

    // F: sem vNF, com vProd -> soma dos itens no Item 0.
    assert!((num(&celula(&rows, K_F, "0", TOT)) - 150.0).abs() <= read_xml::FLOAT_EPSILON);
    assert!((num(&celula(&rows, K_F, "0", PROP)) - 0.0).abs() <= read_xml::FLOAT_EPSILON);
    assert!((num(&celula(&rows, K_F, "1", PROP)) - 100.0).abs() <= read_xml::FLOAT_EPSILON);
    assert!((num(&celula(&rows, K_F, "2", PROP)) - 50.0).abs() <= read_xml::FLOAT_EPSILON);

    // G: item único sem vProd e sem vNF -> vazio.
    assert_eq!(celula(&rows, K_G, "1", TOT), "");
    assert_eq!(celula(&rows, K_G, "1", PROP), "");

    // H: item único zerado explicitamente -> 0.0.
    assert!((num(&celula(&rows, K_H, "1", TOT)) - 0.0).abs() <= read_xml::FLOAT_EPSILON);
    assert!((num(&celula(&rows, K_H, "1", PROP)) - 0.0).abs() <= read_xml::FLOAT_EPSILON);

    // I: rateio proporcional exato entre itens válidos (80 e 40), item 3 vazio.
    assert!((num(&celula(&rows, K_I, "1", PROP)) - 80.0).abs() <= read_xml::FLOAT_EPSILON);
    assert!((num(&celula(&rows, K_I, "2", PROP)) - 40.0).abs() <= read_xml::FLOAT_EPSILON);
    assert_eq!(celula(&rows, K_I, "3", PROP), "");

    // J: tolerância <= 0.02 não rescala itens.
    assert!((num(&celula(&rows, K_J, "0", TOT)) - 150.02).abs() <= read_xml::FLOAT_EPSILON);
    assert!((num(&celula(&rows, K_J, "1", PROP)) - 100.0).abs() <= read_xml::FLOAT_EPSILON);
    assert!((num(&celula(&rows, K_J, "2", PROP)) - 50.0).abs() <= read_xml::FLOAT_EPSILON);

    // K: multi-item todo zerado explicitamente -> 0.0 em todas as linhas.
    for it in ["0", "1", "2"] {
        assert!((num(&celula(&rows, K_K, it, TOT)) - 0.0).abs() <= read_xml::FLOAT_EPSILON);
        assert!((num(&celula(&rows, K_K, it, PROP)) - 0.0).abs() <= read_xml::FLOAT_EPSILON);
    }

    // Auditoria alinhada para todas as 11 notas fiscais.
    for (k, _, _) in &notas {
        let a = Command::new(bin)
            .args(["audit", "-k", k, "-c"])
            .arg(work.path())
            .arg("-x")
            .arg(dir_xml.path())
            .output()
            .unwrap();
        assert!(
            a.status.success(),
            "falsa divergência em {k}:\n{}\n{}",
            String::from_utf8_lossy(&a.stdout),
            String::from_utf8_lossy(&a.stderr)
        );
    }

    // Adulterações: ausência vs zero real devem divergir nos dois sentidos.
    let h = &rows[0];
    let ic = h.iter().position(|c| c == CHAVE).unwrap();
    let ii = h.iter().position(|c| c == ITEM).unwrap();
    let ip = h.iter().position(|c| c == PROP).unwrap();
    let itot = h.iter().position(|c| c == TOT).unwrap();
    for (nome, chave, item, col_idx, valor) in [
        ("bad_a_bug.csv", K_A, "2", ip, "7.41"),
        ("bad_a_zero.csv", K_A, "2", ip, "0.00"),
        ("bad_d_empty_as_zero.csv", K_D, "2", ip, "0.00"),
        ("bad_d_zero_as_empty.csv", K_D, "3", ip, ""),
        ("bad_e_item0_zero.csv", K_E, "0", itot, "0.00"),
        ("bad_g_single_zero.csv", K_G, "1", itot, "0.00"),
    ] {
        let mut fake = rows.clone();
        for r in fake.iter_mut().skip(1) {
            if r[ic] == chave && r[ii] == item {
                r[col_idx] = valor.to_string();
            }
        }
        let bad = work.path().join(nome);
        escrever_csv(&bad, &fake);
        let a = Command::new(bin)
            .args(["audit", "-k", chave, "-c"])
            .arg(&bad)
            .arg("-x")
            .arg(dir_xml.path())
            .output()
            .unwrap();
        assert!(
            !a.status.success(),
            "{nome}: célula '{valor}' passou indevidamente na auditoria"
        );
        assert!(String::from_utf8_lossy(&a.stdout).contains("DIVERGENTE"));
    }

    // Paridade estrita memória vs out-of-core nas 11 notas.
    let out_b = Command::new(bin)
        .args(["-catrb", "-p"])
        .arg(dir_xml.path())
        .current_dir(work_b.path())
        .output()
        .unwrap();
    assert!(
        out_b.status.success(),
        "{}",
        String::from_utf8_lossy(&out_b.stderr)
    );
    assert_eq!(
        fs::read_to_string(&csv_path).unwrap(),
        fs::read_to_string(work_b.path().join("documentos_fiscais-nfes.csv")).unwrap(),
        "paridade -catr vs -catrb quebrada"
    );
}

#[test]
fn test_lote_1000_itens_escala_exatidao_e_nuances() {
    let chave = "35260111111111000191550010000009991000000999".to_string();
    let mut itens = Vec::with_capacity(1_000);
    for idx in 1..=1_000u32 {
        let (v_prod, v_outro) = if idx % 10 == 0 {
            (Some(0.0), None)
        } else if idx % 2 == 0 {
            (Some(10.0), None)
        } else {
            (None, Some(5.0))
        };
        itens.push(InfoNfe {
            nfe: Some(chave.clone()),
            n_item: Some(idx),
            numero_de_itens: 1_000,
            valor_total_nfe: Some(4_000.0),
            valor_total_itens: Some(4_000.0),
            v_prod,
            v_outro,
            ..Default::default()
        });
    }

    assert!((nfe_item_vb01_base(&itens[0])).abs() <= read_xml::FLOAT_EPSILON);
    assert!(!nfe_item_tem_valor(&itens[0]));
    assert!(nfe_item_tem_valor(&itens[9]));
    assert_eq!(nfe_chunk_proportional_values(&itens).len(), 1_000);

    let rows = nfes_to_receita(&itens, false);
    assert_eq!(rows.len(), 1_001);
    assert_eq!(rows[0].numero_item, Some(0));
    assert_eq!(rows[0].valor_total, Some(4_000.0));
    assert_eq!(rows[0].valor_item, Some(0.0));

    let mut soma_itens = 0.0f64;
    for r in rows.iter().skip(1) {
        let n = r.numero_item.unwrap();
        assert_eq!(r.valor_total, Some(0.0));
        if n % 10 == 0 {
            assert_eq!(r.valor_item, Some(0.0));
        } else if n % 2 == 0 {
            assert_eq!(r.valor_item, Some(10.0));
            soma_itens += 10.0;
        } else {
            assert_eq!(r.valor_item, None);
        }
    }
    assert!((soma_itens - 4_000.0).abs() <= read_xml::FLOAT_EPSILON);
}
