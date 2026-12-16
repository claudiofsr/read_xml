//! Casos extremos transversais (Mandamentos 01/02/04/09/11/12):
//! chaves/CNPJ/CPF/modelos, amostragem, filtro BOM/CRLF, ZIP aninhado/corrompido/
//! sem XML, Windows-1252 dentro de ZIP, particionamento `-l`, cancelamento por
//! evento e fidelidade do valor proporcional. Dados estritamente ficticios.
use encoding_rs::WINDOWS_1252;
use read_xml::{
    Chave, Cnpj, Cpf, DVError, ModeloDoc, calcular_dv, contem_chave, formatar_cnpj, formatar_cpf,
    lookup_modelo_desc, nfe::InfoNfe, nfe::NfeProc, nfes_to_receita, validar_chave_acesso,
    visitar_chaves,
};
use std::{
    collections::HashSet,
    fs,
    io::Write,
    path::Path,
    process::{Command, Output},
};
use zip::write::SimpleFileOptions;

const CHAVE_COL: &str = "Chave da Nota Fiscal Eletrônica : NF Item (Todos)";
const ITEM_COL: &str = "Número do Item : NF Item (Todos)";
const TOT_COL: &str = "Valor Total : NF (Todos) SOMA";
const PROP_COL: &str = "Valor da Nota Proporcional : NF Item (Todos) SOMA";

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_read-xml")
}

fn run(args: &[&str], xml: &Path, work: &Path) -> Output {
    Command::new(bin())
        .args(args)
        .arg("-p")
        .arg(xml)
        .current_dir(work)
        .output()
        .unwrap()
}

fn ok(out: &Output) {
    assert!(
        out.status.success(),
        "falhou: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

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

fn cte_simples(chave: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<cteProc versao="4.00" xmlns="http://www.portalfiscal.inf.br/cte">
<CTe><infCte Id="CTe{chave}" versao="4.00">
<ide><CFOP>5352</CFOP><nCT>1</nCT><dhEmi>2026-01-10T10:00:00-03:00</dhEmi><UFIni>SP</UFIni><xMunIni>SAO PAULO</xMunIni><UFFim>SP</UFFim><xMunFim>CAMPINAS</xMunFim><toma3><toma>3</toma></toma3></ide>
<emit><CNPJ>11111111000191</CNPJ><xNome>TRANSPORTADORA MODELO LTDA</xNome><CRT>3</CRT></emit>
<dest><CNPJ>33333333000191</CNPJ><xNome>DESTINATARIO MODELO LTDA</xNome></dest>
<vPrest><vTPrest>250.00</vTPrest><vRec>250.00</vRec></vPrest>
<imp><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imp>
</infCte></CTe>
<protCTe versao="4.00"><infProt><chCTe>{chave}</chCTe><cStat>100</cStat></infProt></protCTe>
</cteProc>"#
    )
}

fn zip_write(path: &Path, entries: &[(&str, Vec<u8>)]) {
    let file = fs::File::create(path).unwrap();
    let mut zw = zip::ZipWriter::new(file);
    for (name, data) in entries {
        zw.start_file(*name, SimpleFileOptions::default()).unwrap();
        zw.write_all(data).unwrap();
    }
    zw.finish().unwrap();
}

fn rows(path: &Path) -> Vec<Vec<String>> {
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

fn cell(rs: &[Vec<String>], chave: &str, item: &str, col: &str) -> String {
    let h = &rs[0];
    let ic = h.iter().position(|c| c == CHAVE_COL).unwrap();
    let ii = h.iter().position(|c| c == ITEM_COL).unwrap();
    let ix = h.iter().position(|c| c == col).unwrap();
    rs.iter()
        .skip(1)
        .find(|r| r[ic] == chave && r[ii] == item)
        .unwrap()[ix]
        .clone()
}

fn write_csv(path: &Path, rs: &[Vec<String>]) {
    let mut w = csv::WriterBuilder::new()
        .delimiter(b';')
        .from_path(path)
        .unwrap();
    for r in rs {
        w.write_record(r).unwrap();
    }
    w.flush().unwrap();
}

fn chaves_distintas(rs: &[Vec<String>]) -> HashSet<String> {
    let ic = rs[0].iter().position(|c| c == CHAVE_COL).unwrap();
    rs.iter().skip(1).map(|r| r[ic].clone()).collect()
}

#[test]
fn chave_cnpj_cpf_modelo_extremos() {
    let corpo = "35260112ABC3450001DE55001000000123100000012";
    assert_eq!(corpo.len(), 43);
    let dv = calcular_dv(corpo).unwrap();
    let texto = format!("{corpo}{dv}");
    let chave = Chave::from_raw(&texto).unwrap();
    assert!(chave.dv_valido());
    assert_eq!(chave.modelo(), ModeloDoc::Nfe55);
    assert_eq!(chave.emitente_doc(), "12ABC3450001DE");

    let ruidoso = format!(
        "'\" {}.{}-{} \"'",
        &texto[..14],
        &texto[14..28],
        &texto[28..]
    );
    let lower = texto.to_ascii_lowercase();
    assert_eq!(Chave::new(&ruidoso), Some(chave));
    assert_eq!(Chave::new(&lower), Some(chave));
    assert_eq!(chave.to_string(), texto);
    assert!(!chave.as_str().contains(['\'', '"']));

    assert!(Chave::from_raw(&format!("A{}", &texto[1..])).is_none());
    assert!(Chave::from_raw(&format!("{}A{}", &texto[..20], &texto[21..])).is_none());
    assert!(Chave::new(&format!("{texto}9")).is_none());
    assert!(Chave::new(&"1".repeat(43)).is_none());

    let ultimo = if texto.ends_with('0') { '1' } else { '0' };
    let invalida = format!("{}{ultimo}", &texto[..43]);
    assert_eq!(
        validar_chave_acesso(&invalida),
        Err(DVError::DigitoVerificadorIncorreto)
    );
    assert_eq!(calcular_dv("123"), Err(DVError::TamanhoInvalido));

    let ruido = format!("{} {texto} {}", "9".repeat(43), "9".repeat(45));
    let mut vistas = Vec::new();
    visitar_chaves(&ruido, |k| {
        vistas.push(k);
        std::ops::ControlFlow::Continue(())
    });
    assert_eq!(vistas, vec![chave]);
    assert!(contem_chave(&ruido, &HashSet::from([chave])));

    assert!(Cnpj::new("12ABC345000100").is_some());
    assert!(Cnpj::parse_valido("12ABC345000100").is_err());
    assert!(Cnpj::parse_valido("00000000000000").is_err());
    assert_eq!(formatar_cnpj("12abc3450001de"), "12.ABC.345/0001-DE");
    assert!(Cpf::parse_valido("11111111111").is_err());
    assert_eq!(formatar_cpf("12a34567b89"), "12A.345.67B-89");

    assert_eq!(ModeloDoc::from_code("1"), Some(ModeloDoc::NotaFiscal01));
    assert_eq!(ModeloDoc::from_code("8b"), Some(ModeloDoc::CtrcAvulso8B));
    assert_eq!(
        ModeloDoc::from_code("35"),
        Some(ModeloDoc::Outro("35".to_string()))
    );
    assert_eq!(lookup_modelo_desc("35"), "");
    assert!(ModeloDoc::Mdfe58.is_dfe_eletronico());
    assert!(!ModeloDoc::Telecomunicacao22.is_dfe_eletronico());
}

#[test]
fn cli_delimitador_nao_ascii_rejeitado() {
    let dir = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let k = "35260111111111000191550010000000101000000101";
    fs::write(
        dir.path().join("nfe.xml"),
        nfe(k, &det("1", "<vProd>10.00</vProd>"), Some("10.00")),
    )
    .unwrap();
    let out = run(&["-c", "-a", "-d", "§"], dir.path(), work.path());
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("delimitador CSV invalido"));
}

#[test]
fn cli_amostragem_validacao_topo_random_e_paridade() {
    let dir = tempfile::tempdir().unwrap();
    let ks = [
        ("35260111111111000191550010000000101000000101", "10.00"),
        ("35260111111111000191550010000000201000000202", "20.00"),
        ("35260111111111000191550010000000301000000303", "30.00"),
    ];
    for (k, v) in ks {
        fs::write(
            dir.path().join(format!("{k}.xml")),
            nfe(k, &det("1", &format!("<vProd>{v}</vProd>")), Some(v)),
        )
        .unwrap();
    }
    let csv_name = "documentos_fiscais-nfes.csv";

    let zero = run(&["-catr", "--amostragem", "0"], dir.path(), dir.path());
    assert!(!zero.status.success());
    assert!(String::from_utf8_lossy(&zero.stderr).contains("maior que zero"));
    let excesso = run(
        &["-catr", "--amostragem", "3", "--maiores", "5"],
        dir.path(),
        dir.path(),
    );
    assert!(!excesso.status.success());

    let w_top = tempfile::tempdir().unwrap();
    ok(&run(
        &[
            "-catr",
            "--amostragem",
            "2",
            "--maiores",
            "2",
            "--seed",
            "5",
        ],
        dir.path(),
        w_top.path(),
    ));
    let rs = rows(&w_top.path().join(csv_name));
    assert_eq!(
        chaves_distintas(&rs),
        HashSet::from([ks[1].0.to_string(), ks[2].0.to_string()])
    );
    assert_eq!(rs.len(), 3, "2 notas de 1 item, sem Item 0 sintetico");

    let w_rand = tempfile::tempdir().unwrap();
    ok(&run(
        &["-catr", "--amostragem", "2", "--random", "2", "--seed", "5"],
        dir.path(),
        w_rand.path(),
    ));
    let rs = rows(&w_rand.path().join(csv_name));
    let unicas = chaves_distintas(&rs);
    assert_eq!(unicas.len(), 2);
    assert!(
        unicas
            .iter()
            .all(|k| ks.iter().any(|&(kk, _)| kk == k.as_str()))
    );

    let w_mem = tempfile::tempdir().unwrap();
    let w_ooc = tempfile::tempdir().unwrap();
    let args_mem = [
        "-catr",
        "--amostragem",
        "2",
        "--maiores",
        "1",
        "--seed",
        "9",
    ];
    let args_ooc = [
        "-catrb",
        "--amostragem",
        "2",
        "--maiores",
        "1",
        "--seed",
        "9",
    ];
    ok(&run(&args_mem, dir.path(), w_mem.path()));
    ok(&run(&args_ooc, dir.path(), w_ooc.path()));
    assert_eq!(
        fs::read_to_string(w_mem.path().join(csv_name)).unwrap(),
        fs::read_to_string(w_ooc.path().join(csv_name)).unwrap(),
        "paridade de amostragem -catr vs -catrb quebrada"
    );
}

#[test]
fn cli_linhas_particionadas_paridade_e_sem_aspas() {
    let dir = tempfile::tempdir().unwrap();
    let k1 = "35260111111111000191550010000000201000000202";
    let k2 = "35260111111111000191550010000000101000000101";
    let kc = "35260111111111000191570010000000011000000011";
    fs::write(
        dir.path().join("a.xml"),
        nfe(k1, &det("1", "<vProd>10.00</vProd>"), Some("10.00")),
    )
    .unwrap();
    fs::write(
        dir.path().join("b.xml"),
        nfe(k2, &det("1", "<vProd>20.00</vProd>"), Some("20.00")),
    )
    .unwrap();
    fs::write(dir.path().join("c.xml"), cte_simples(kc)).unwrap();

    let w_mem = tempfile::tempdir().unwrap();
    let w_ooc = tempfile::tempdir().unwrap();
    ok(&run(&["-catr", "-l", "900"], dir.path(), w_mem.path()));
    ok(&run(&["-catrb", "-l", "900"], dir.path(), w_ooc.path()));
    for w in [w_mem.path(), w_ooc.path()] {
        let nfes = fs::read_to_string(w.join("nfes-00001.txt")).unwrap();
        let linhas: Vec<&str> = nfes.lines().collect();
        assert_eq!(linhas, vec![k2, k1], "chaves ordenadas, uma por linha");
        assert!(!nfes.contains(['\'', '"']));
        let ctes = fs::read_to_string(w.join("ctes-00001.txt")).unwrap();
        assert_eq!(ctes.lines().collect::<Vec<_>>(), vec![kc]);
    }
    for name in ["documentos_fiscais-nfes.csv", "documentos_fiscais-ctes.csv"] {
        assert_eq!(
            fs::read_to_string(w_mem.path().join(name)).unwrap(),
            fs::read_to_string(w_ooc.path().join(name)).unwrap(),
            "paridade -l memoria vs out-of-core em {name}"
        );
    }
}

#[test]
fn cli_zip_aninhado_corrompido_e_sem_xml() {
    let k = "35260111111111000191550010000000101000000101";
    let xml = nfe(k, &det("1", "<vProd>100.00</vProd>"), Some("100.00"));
    let csv_name = "documentos_fiscais-nfes.csv";

    let solto = tempfile::tempdir().unwrap();
    fs::write(solto.path().join("nfe.xml"), &xml).unwrap();
    let w_base = tempfile::tempdir().unwrap();
    ok(&run(&["-catr"], solto.path(), w_base.path()));
    let base = fs::read_to_string(w_base.path().join(csv_name)).unwrap();

    let aninhado = tempfile::tempdir().unwrap();
    let inner = aninhado.path().join("inner.zip");
    zip_write(&inner, &[("nfe.xml", xml.clone().into_bytes())]);
    let outer = aninhado.path().join("outer.zip");
    zip_write(&outer, &[("inner.zip", fs::read(&inner).unwrap())]);
    let w_nest = tempfile::tempdir().unwrap();
    ok(&run(&["-catr"], &outer, w_nest.path()));
    assert_eq!(
        base,
        fs::read_to_string(w_nest.path().join(csv_name)).unwrap(),
        "ZIP aninhado deve produzir o mesmo CSV do XML solto"
    );

    let misto = tempfile::tempdir().unwrap();
    fs::write(misto.path().join("nfe.xml"), &xml).unwrap();
    fs::write(misto.path().join("ruim.zip"), b"isto nao e um zip").unwrap();
    let w_mix = tempfile::tempdir().unwrap();
    let out = run(&["-catr"], misto.path(), w_mix.path());
    ok(&out);
    assert!(
        fs::read_to_string(w_mix.path().join(csv_name))
            .unwrap()
            .contains(k)
    );
    assert!(w_mix.path().join(csv_name).exists());

    let vazio = tempfile::tempdir().unwrap();
    let sem_xml = vazio.path().join("sem_xml.zip");
    zip_write(&sem_xml, &[("leia-me.txt", b"nada fiscal".to_vec())]);
    let w_empty = tempfile::tempdir().unwrap();
    let out = run(&["-catr"], &sem_xml, w_empty.path());
    ok(&out);
    assert!(String::from_utf8_lossy(&out.stderr).contains("nenhum arquivo"));
    assert!(!w_empty.path().join(csv_name).exists());
}

#[test]
fn cli_windows1252_dentro_de_zip() {
    let k = "35260111111111000191550010000000101000000101";
    let xml = nfe(
        k,
        &det("1", "<vProd>10.00</vProd>").replace("ITEM FICTICIO 1", "PEÇA ACENTUAÇÃO"),
        Some("10.00"),
    )
    .replace("encoding=\"utf-8\"", "encoding=\"Windows-1252\"");
    let bytes = WINDOWS_1252.encode(&xml).0.into_owned();
    assert!(bytes.contains(&0xC7), "Ç em Windows-1252");
    let dir = tempfile::tempdir().unwrap();
    let zp = dir.path().join("lote.zip");
    zip_write(&zp, &[("nfe.xml", bytes)]);
    let work = tempfile::tempdir().unwrap();
    ok(&run(&["-catr"], &zp, work.path()));
    let csv = fs::read_to_string(work.path().join("documentos_fiscais-nfes.csv")).unwrap();
    assert!(
        csv.contains("PEÇA ACENTUAÇÃO"),
        "acentuacao corrompida: {csv}"
    );
}

#[test]
fn cli_filtro_bom_crlf_minusculas_e_ausentes() {
    let k = "35260112ABC3450001DE550010000001231000000123";
    let ausente = "35260111111111000191550010000000991000000999";
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("nfe.xml"),
        nfe(k, &det("1", "<vProd>10.00</vProd>"), Some("10.00")),
    )
    .unwrap();
    let keys = dir.path().join("chaves.txt");
    let mut bytes = vec![0xEF, 0xBB, 0xBF];
    bytes.extend_from_slice(
        format!(
            "{}\r\n{ausente}\r\n# comentario\r\n",
            k.to_ascii_lowercase()
        )
        .as_bytes(),
    );
    fs::write(&keys, bytes).unwrap();
    let work = tempfile::tempdir().unwrap();
    let out = run(
        &["-catr", "-f", keys.to_str().unwrap(), "-e"],
        dir.path(),
        work.path(),
    );
    ok(&out);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        ausente,
        "stdout deve conter apenas a chave ausente, sem cabecalho"
    );
    let csv = fs::read_to_string(work.path().join("documentos_fiscais-nfes.csv")).unwrap();
    assert!(csv.contains(k));
    assert!(!csv.contains(&format!("'{k}'")) && !csv.contains(&format!("\"{k}\"")));

    let bad = dir.path().join("ruins.txt");
    fs::write(&bad, "123\r\n").unwrap();
    let out = run(
        &["-catr", "-f", bad.to_str().unwrap()],
        dir.path(),
        work.path(),
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("inválida"));
}

#[test]
fn audit_cancelamento_evento_apenas_sim_nao_e_inspecao() {
    let k = "35260111111111000191550010000000101000000101";
    let dir = tempfile::tempdir().unwrap();
    let evento = format!(
        r#"<procEventoNFe versao="1.00"><evento versao="1.00"><infEvento Id="ID110111"><cOrgao>35</cOrgao><tpAmb>1</tpAmb><CNPJ>11111111000191</CNPJ><chNFe>{k}</chNFe><dhEvento>2026-01-11T10:00:00-03:00</dhEvento><tpEvento>110111</tpEvento><nSeqEvento>1</nSeqEvento><detEvento versao="1.00"><descEvento>Cancelamento</descEvento><nProt>123</nProt><xJust>Cancelamento ficticio de teste</xJust></detEvento></infEvento></evento><retEvento versao="1.00"><infEvento><cStat>135</cStat></infEvento></retEvento></procEventoNFe>"#
    );
    fs::write(dir.path().join(format!("{k}_evento.xml")), evento).unwrap();
    let work = tempfile::tempdir().unwrap();
    let header = vec![CHAVE_COL.to_string(), "Cancelada : NF (Todos)".to_string()];
    let csv_sim = work.path().join("sim.csv");
    let csv_nao = work.path().join("nao.csv");
    write_csv(
        &csv_sim,
        &[header.clone(), vec![k.to_string(), "Sim".to_string()]],
    );
    write_csv(&csv_nao, &[header, vec![k.to_string(), "Não".to_string()]]);

    let out = Command::new(bin())
        .args(["audit", "-k", k, "-c"])
        .arg(&csv_sim)
        .arg("-x")
        .arg(dir.path())
        .output()
        .unwrap();
    ok(&out);

    let out = Command::new(bin())
        .args(["audit", "-k", k, "-c"])
        .arg(&csv_nao)
        .arg("-x")
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("INCONSISTENTE"));

    let out = Command::new(bin())
        .args(["audit", "-k", k, "-x"])
        .arg(dir.path())
        .arg("--inspecionar-xml")
        .output()
        .unwrap();
    ok(&out);
    let s = String::from_utf8_lossy(&out.stdout);
    assert!(s.contains("EVENTO/NFE") && s.contains(k));
}

#[test]
fn receita_sem_base_positiva_nunca_replica_vnf_nem_rateia_indtot() {
    let k = "35260111111111000191550010000000101000000101".to_string();
    let base = InfoNfe {
        nfe: Some(k.clone()),
        numero_de_itens: 2,
        valor_total_nfe: Some(100.0),
        ..Default::default()
    };
    let zeros = [
        InfoNfe {
            n_item: Some(1),
            v_prod: Some(0.0),
            v_item_total: Some(0.0),
            ..base.clone()
        },
        InfoNfe {
            n_item: Some(2),
            v_prod: Some(0.0),
            v_item_total: Some(0.0),
            ..base.clone()
        },
    ];
    let rs = nfes_to_receita(&zeros, false);
    assert_eq!(rs[0].valor_total, Some(100.0));
    assert_eq!(rs[1].valor_item, Some(0.0));
    assert_eq!(rs[2].valor_item, Some(0.0));

    let indtot = [
        InfoNfe {
            n_item: Some(1),
            v_prod: Some(100.0),
            v_item_total: Some(0.0),
            valor_total_nfe: Some(50.0),
            valor_total_itens: Some(100.0),
            ..base.clone()
        },
        InfoNfe {
            n_item: Some(2),
            v_prod: Some(0.0),
            v_item_total: Some(0.0),
            valor_total_nfe: Some(50.0),
            valor_total_itens: Some(100.0),
            ..base
        },
    ];
    let rs = nfes_to_receita(&indtot, false);
    assert_eq!(rs[1].valor_item, Some(0.0));
    assert_eq!(rs[2].valor_item, Some(0.0));
}

#[test]
fn receita_vb01_negativo_exposto_e_vitem_sem_vprod() {
    let k_neg = "35260111111111000191550010000000201000000202";
    let xml = nfe(
        k_neg,
        &format!(
            "{}{}",
            det("1", "<vProd>10.00</vProd><vDesc>20.00</vDesc>"),
            det("2", "<vProd>100.00</vProd>")
        ),
        Some("90.00"),
    );
    let proc: NfeProc = quick_xml::de::from_str(&xml).unwrap();
    let rs = nfes_to_receita(&proc.get_infos(), false);
    assert_eq!(rs[0].valor_total, Some(90.0));
    assert_eq!(rs[1].valor_item, Some(-10.0));
    assert_eq!(rs[2].valor_item, Some(100.0));

    let k_vi = "35260111111111000191550010000000301000000303";
    let det_vitem = "<det nItem=\"1\"><prod><xProd>ITEM 1</xProd><NCM>84713019</NCM><CFOP>5102</CFOP></prod><imposto><ICMS><ICMS40><CST>40</CST></ICMS40></ICMS></imposto><vItem>40.00</vItem></det>";
    let xml = nfe(
        k_vi,
        &format!("{det_vitem}{}", det("2", "<vProd>60.00</vProd>")),
        None,
    );
    let proc: NfeProc = quick_xml::de::from_str(&xml).unwrap();
    let rs = nfes_to_receita(&proc.get_infos(), false);
    assert_eq!(
        rs[0].valor_total,
        Some(100.0),
        "soma fiel dos itens validos"
    );
    assert_eq!(rs[1].valor_item, Some(40.0));
    assert_eq!(rs[2].valor_item, Some(60.0));
}

#[test]
fn cli_audit_vnf_nao_replicado_paridade_e_adulteracao_reprovada() {
    let k = "35260111111111000191550010000000101000000101";
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("nfe.xml"),
        nfe(
            k,
            &format!(
                "{}{}",
                det("1", "<vProd>0.00</vProd>"),
                det("2", "<vProd>0.00</vProd>")
            ),
            Some("100.00"),
        ),
    )
    .unwrap();
    let work = tempfile::tempdir().unwrap();
    let work_b = tempfile::tempdir().unwrap();
    ok(&run(&["-catr"], dir.path(), work.path()));
    ok(&run(&["-catrb"], dir.path(), work_b.path()));
    let csv_path = work.path().join("documentos_fiscais-nfes.csv");
    assert_eq!(
        fs::read_to_string(&csv_path).unwrap(),
        fs::read_to_string(work_b.path().join("documentos_fiscais-nfes.csv")).unwrap(),
    );
    let rs = rows(&csv_path);
    assert_eq!(cell(&rs, k, "0", TOT_COL), "100.0");
    assert_eq!(cell(&rs, k, "1", PROP_COL), "0.0");
    assert_eq!(cell(&rs, k, "2", PROP_COL), "0.0");

    let out = Command::new(bin())
        .args(["audit", "-k", k, "-c"])
        .arg(work.path())
        .arg("-x")
        .arg(dir.path())
        .output()
        .unwrap();
    ok(&out);

    let h = &rs[0];
    let ic = h.iter().position(|c| c == CHAVE_COL).unwrap();
    let ii = h.iter().position(|c| c == ITEM_COL).unwrap();
    let ip = h.iter().position(|c| c == PROP_COL).unwrap();
    let mut fake = rs.clone();
    for r in fake.iter_mut().skip(1) {
        if r[ic] == k && r[ii] == "1" {
            r[ip] = "100.00".to_string();
        }
    }
    let bad = work.path().join("adulterado.csv");
    write_csv(&bad, &fake);
    let out = Command::new(bin())
        .args(["audit", "-k", k, "-c"])
        .arg(&bad)
        .arg("-x")
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("DIVERGENTE"));
}
