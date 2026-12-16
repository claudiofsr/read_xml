//! Regressão (Mandamento 02): item multi-item sem vProd/vItem nunca recebe valor
//! inventado a partir de acessórios; Item 0 é obrigatório; linhas 1..N do layout
//! Receita têm Valor Total SOMA = 0.00 quando o total é conhecido.
use std::fs;
use std::process::Command;

const CHAVE: &str = "Chave da Nota Fiscal Eletrônica : NF Item (Todos)";
const ITEM: &str = "Número do Item : NF Item (Todos)";
const TOT: &str = "Valor Total : NF (Todos) SOMA";
const PROP: &str = "Valor da Nota Proporcional : NF Item (Todos) SOMA";

fn nfe_xml(chave: &str, dets: &str, v_nf: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<nfeProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/nfe">
<NFe><infNFe Id="NFe{chave}" versao="4.00">
<ide><nNF>10</nNF><dhEmi>2026-01-10T09:00:00-03:00</dhEmi><tpNF>1</tpNF></ide>
<emit><CNPJ>11111111000191</CNPJ><xNome>EMPRESA MODELO LTDA</xNome><CRT>3</CRT></emit>
{dets}
<total><ICMSTot><vNF>{v_nf}</vNF></ICMSTot></total>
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
    let headers: Vec<String> = rdr.headers().unwrap().iter().map(String::from).collect();
    let mut out = vec![headers];
    for r in rdr.records() {
        out.push(r.unwrap().iter().map(String::from).collect());
    }
    out
}

fn celula(rows: &[Vec<String>], chave: &str, item: &str, col: &str) -> String {
    let h = &rows[0];
    let (ic, ii, ix) = (
        h.iter().position(|c| c == CHAVE).unwrap(),
        h.iter().position(|c| c == ITEM).unwrap(),
        h.iter().position(|c| c == col).unwrap(),
    );
    rows.iter()
        .skip(1)
        .find(|r| r[ic] == chave && r[ii] == item)
        .unwrap()[ix]
        .clone()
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
fn test_item_sem_vprod_fica_vazio_e_auditoria_nao_inventa() {
    let dir_xml = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let k_multi = "35260111111111000191550010000000101000000101";
    let k_single = "35260111111111000191550010000000201000000202";

    let dets_multi = concat!(
        "<det nItem=\"1\"><prod><xProd>ITEM COM VALOR</xProd><NCM>84713019</NCM>",
        "<CFOP>5102</CFOP><vProd>100.00</vProd></prod>",
        "<imposto><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imposto></det>",
        "<det nItem=\"2\"><prod><xProd>ITEM SEM VPROD</xProd><NCM>84713019</NCM>",
        "<CFOP>5102</CFOP><vDesc>5.00</vDesc><vOutro>3.00</vOutro></prod>",
        "<imposto><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imposto></det>",
    );
    let det_single = concat!(
        "<det nItem=\"1\"><prod><xProd>ITEM UNICO SEM VPROD</xProd><NCM>84713019</NCM>",
        "<CFOP>5102</CFOP></prod>",
        "<imposto><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imposto></det>",
    );
    fs::write(
        dir_xml.path().join("multi.xml"),
        nfe_xml(k_multi, dets_multi, "100.00"),
    )
    .unwrap();
    fs::write(
        dir_xml.path().join("single.xml"),
        nfe_xml(k_single, det_single, "50.00"),
    )
    .unwrap();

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

    assert_eq!(celula(&rows, k_multi, "0", TOT), "100.0");
    assert_eq!(celula(&rows, k_multi, "0", PROP), "0.0");
    assert_eq!(celula(&rows, k_multi, "1", PROP), "100.0");
    assert_eq!(celula(&rows, k_multi, "1", TOT), "0.0");
    assert_eq!(
        celula(&rows, k_multi, "2", PROP),
        "",
        "valor inventado a partir de acessórios"
    );
    assert_eq!(celula(&rows, k_multi, "2", TOT), "0.0");
    assert_eq!(celula(&rows, k_single, "1", PROP), "50.0");
    assert_eq!(celula(&rows, k_single, "1", TOT), "50.0");

    let audit_ok = Command::new(bin)
        .args(["audit", "-k", k_multi, "-c"])
        .arg(work.path())
        .arg("-x")
        .arg(dir_xml.path())
        .output()
        .unwrap();
    assert!(
        audit_ok.status.success(),
        "auditoria não pode divergir do CSV fiel:\n{}\n{}",
        String::from_utf8_lossy(&audit_ok.stdout),
        String::from_utf8_lossy(&audit_ok.stderr)
    );

    let h = &rows[0];
    let (ic, ii, it) = (
        h.iter().position(|c| c == CHAVE).unwrap(),
        h.iter().position(|c| c == ITEM).unwrap(),
        h.iter().position(|c| c == TOT).unwrap(),
    );

    let mut adulterado = rows.clone();
    for r in adulterado.iter_mut().skip(1) {
        if r[ic] == k_multi && r[ii] == "1" {
            r[it] = "100.0".to_string();
        }
    }
    let bad1 = work.path().join(" adulterado_total.csv".trim());
    escrever_csv(&bad1, &adulterado);
    let out1 = Command::new(bin)
        .args(["audit", "-k", k_multi, "-c"])
        .arg(&bad1)
        .arg("-x")
        .arg(dir_xml.path())
        .output()
        .unwrap();
    assert!(
        !out1.status.success(),
        "SOMA adulterado no item passou na auditoria"
    );
    assert!(String::from_utf8_lossy(&out1.stdout).contains("DIVERGENTE"));

    let sem_item0: Vec<Vec<String>> = rows
        .iter()
        .enumerate()
        .filter(|(idx, r)| *idx == 0 || !(r[ic] == k_multi && r[ii] == "0"))
        .map(|(_, r)| r.clone())
        .collect();
    let bad2 = work.path().join("sem_item0.csv");
    escrever_csv(&bad2, &sem_item0);
    let out2 = Command::new(bin)
        .args(["audit", "-k", k_multi, "-c"])
        .arg(&bad2)
        .arg("-x")
        .arg(dir_xml.path())
        .output()
        .unwrap();
    assert!(!out2.status.success(), "Item 0 ausente passou na auditoria");
    let s2 = String::from_utf8_lossy(&out2.stdout);
    assert!(
        s2.contains("Item 0") && s2.contains("NAO encontrado"),
        "{s2}"
    );
}
